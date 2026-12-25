//! How finely far ground is drawn, and what a frame spends on it (#2067).

use kooch_ecs::reflect::FieldChoice;

/// What the terrain reads of the settings.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TerrainTiles {
    /// The first level whose faces get a tile of their own; `u32::MAX` for none.
    pub level: u32,
    /// Batches of a tile's points a frame paints, 1024 points each.
    pub work: u32,
}

impl TerrainTiles {
    pub(super) fn from_asset(level: u32, work: u32) -> Self {
        Self {
            level: if level == 0 { u32::MAX } else { level },
            work: work.clamp(1, 1 << 16),
        }
    }
}

impl Default for TerrainTiles {
    fn default() -> Self {
        Self::from_asset(default_terrain_tiles(), default_terrain_tile_work())
    }
}

/// 🔴 Serialised into user projects, so append-only.
pub(super) const TERRAIN_TILES_CHOICES: &[FieldChoice] = &[
    FieldChoice {
        label: "Off — far ground is as fine as its mesh",
        value: 0,
    },
    FieldChoice {
        label: "From the planet's LOD distance",
        value: 1,
    },
    FieldChoice {
        label: "From 2x the LOD distance",
        value: 2,
    },
    FieldChoice {
        label: "From 4x the LOD distance",
        value: 3,
    },
    FieldChoice {
        label: "From 8x the LOD distance",
        value: 4,
    },
];

pub(super) const TERRAIN_TILE_WORK_CHOICES: &[FieldChoice] = &[
    FieldChoice {
        label: "128 — the least a frame can feel",
        value: 128,
    },
    FieldChoice {
        label: "256 — handheld",
        value: 256,
    },
    FieldChoice {
        label: "512",
        value: 512,
    },
    FieldChoice {
        label: "1024",
        value: 1024,
    },
    FieldChoice {
        label: "2048 — far ground settles soonest",
        value: 2048,
    },
];

/// Nearer than twice the LOD distance a vertex every metre already says it all.
pub(super) fn default_terrain_tiles() -> u32 {
    2
}

pub(super) fn default_terrain_tile_work() -> u32 {
    512
}
