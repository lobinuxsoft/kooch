//! The global illumination group's defaults and choices (#450).

pub(super) fn default_gi_ray_provider() -> u32 {
    crate::gi::GiSettings::default().ray_provider
}

pub(super) const GI_RAY_PROVIDER_CHOICES: &[kooch_ecs::reflect::FieldChoice] = &[
    kooch_ecs::reflect::FieldChoice {
        label: "Auto",
        value: crate::gi::RAYS_AUTO as i64,
    },
    kooch_ecs::reflect::FieldChoice {
        label: "Terrain field only",
        value: crate::gi::RAYS_SCREEN as i64,
    },
    kooch_ecs::reflect::FieldChoice {
        label: "Hardware",
        value: crate::gi::RAYS_HARDWARE as i64,
    },
];

pub(super) fn default_gi_hardware_reach() -> f32 {
    crate::gi::GiSettings::default().hardware_reach
}

pub(super) const GI_HARDWARE_REACH_RANGE: kooch_ecs::reflect::FieldRange =
    kooch_ecs::reflect::FieldRange {
        min: 10.0,
        max: 5_000.0,
        step: 10.0,
    };

pub(super) fn default_gi_field_reach() -> f32 {
    crate::gi::GiSettings::default().field_reach
}

pub(super) const GI_FIELD_REACH_RANGE: kooch_ecs::reflect::FieldRange =
    kooch_ecs::reflect::FieldRange {
        min: 8.0,
        max: 256.0,
        step: 8.0,
    };

pub(super) fn default_gi_probes() -> u32 {
    crate::gi::GiSettings::default().probes
}

/// 🔴 Serialised into user projects, so append-only.
pub(super) const GI_PROBES_CHOICES: &[kooch_ecs::reflect::FieldChoice] = &[
    kooch_ecs::reflect::FieldChoice {
        label: "8 192 probes",
        value: 8_192,
    },
    kooch_ecs::reflect::FieldChoice {
        label: "16 384 probes",
        value: 16_384,
    },
    kooch_ecs::reflect::FieldChoice {
        label: "32 768 probes",
        value: 32_768,
    },
    kooch_ecs::reflect::FieldChoice {
        label: "65 536 probes",
        value: 65_536,
    },
];

pub(super) fn default_gi_probe_spacing() -> f32 {
    crate::gi::GiSettings::default().probe_spacing
}

pub(super) const GI_PROBE_SPACING_RANGE: kooch_ecs::reflect::FieldRange =
    kooch_ecs::reflect::FieldRange {
        min: 0.05,
        max: 2.0,
        step: 0.05,
    };

pub(super) fn default_gi_probe_density() -> f32 {
    crate::gi::GiSettings::default().probe_density
}

pub(super) const GI_PROBE_DENSITY_RANGE: kooch_ecs::reflect::FieldRange =
    kooch_ecs::reflect::FieldRange {
        min: 8.0,
        max: 48.0,
        step: 1.0,
    };

pub(super) fn default_gi_probe_cascades() -> u32 {
    crate::gi::GiSettings::default().probe_cascades
}

/// 🔴 Serialised into user projects, so append-only.
pub(super) const GI_PROBE_CASCADES_CHOICES: &[kooch_ecs::reflect::FieldChoice] = &[
    kooch_ecs::reflect::FieldChoice {
        label: "2 cascades",
        value: 2,
    },
    kooch_ecs::reflect::FieldChoice {
        label: "3 cascades",
        value: 3,
    },
    kooch_ecs::reflect::FieldChoice {
        label: "4 cascades",
        value: 4,
    },
];

pub(super) fn default_gi_probe_tile() -> u32 {
    crate::gi::GiSettings::default().probe_tile
}

/// 🔴 Serialised into user projects, so append-only.
pub(super) const GI_PROBE_TILE_CHOICES: &[kooch_ecs::reflect::FieldChoice] = &[
    kooch_ecs::reflect::FieldChoice {
        label: "One ray per 2×2 pixels",
        value: 2,
    },
    kooch_ecs::reflect::FieldChoice {
        label: "One ray per 4×4 pixels",
        value: 4,
    },
    kooch_ecs::reflect::FieldChoice {
        label: "One ray per 8×8 pixels — cheapest",
        value: 8,
    },
];

pub(super) fn default_gi_probe_grid() -> u32 {
    crate::gi::GiSettings::default().probe_grid
}

/// 🔴 Serialised into user projects, so append-only.
pub(super) const GI_PROBE_GRID_CHOICES: &[kooch_ecs::reflect::FieldChoice] = &[
    kooch_ecs::reflect::FieldChoice {
        label: "Every pixel",
        value: 1,
    },
    kooch_ecs::reflect::FieldChoice {
        label: "One pixel in 2×2",
        value: 2,
    },
    kooch_ecs::reflect::FieldChoice {
        label: "One pixel in 4×4 — cheapest",
        value: 4,
    },
];

pub(super) fn default_gi_probe_extra() -> f32 {
    crate::gi::GiSettings::default().probe_extra
}

pub(super) const GI_PROBE_EXTRA_RANGE: kooch_ecs::reflect::FieldRange =
    kooch_ecs::reflect::FieldRange {
        min: 0.0,
        max: 2.0,
        step: 0.05,
    };

pub(super) fn default_gi_probe_bounce() -> u32 {
    crate::gi::GiSettings::default().probe_bounce
}

/// 🔴 Serialised into user projects, so append-only.
pub(super) const GI_PROBE_BOUNCE_CHOICES: &[kooch_ecs::reflect::FieldChoice] = &[
    kooch_ecs::reflect::FieldChoice {
        label: "Off — light bounces once",
        value: 0,
    },
    kooch_ecs::reflect::FieldChoice {
        label: "A ray from every hit",
        value: 1,
    },
    kooch_ecs::reflect::FieldChoice {
        label: "A ray from one hit in 2",
        value: 2,
    },
    kooch_ecs::reflect::FieldChoice {
        label: "A ray from one hit in 4",
        value: 4,
    },
];

pub(super) fn default_gi_probe_decay() -> f32 {
    crate::gi::GiSettings::default().probe_decay
}

pub(super) const GI_PROBE_DECAY_RANGE: kooch_ecs::reflect::FieldRange =
    kooch_ecs::reflect::FieldRange {
        min: 0.8,
        max: 0.995,
        step: 0.005,
    };

impl super::RenderSettings {
    /// The GI, as the frame wants it.
    pub fn gi(&self) -> crate::gi::GiSettings {
        crate::gi::GiSettings {
            enabled: self.gi_enabled,
            ray_provider: self.gi_ray_provider,
            hardware_reach: self.gi_hardware_reach,
            field_reach: self.gi_field_reach,
            probes: self.gi_probes,
            probe_spacing: self.gi_probe_spacing,
            probe_density: self.gi_probe_density,
            probe_cascades: self.gi_probe_cascades,
            probe_tile: self.gi_probe_tile,
            probe_grid: self.gi_probe_grid,
            probe_extra: self.gi_probe_extra,
            probe_bounce: self.gi_probe_bounce,
            probe_decay: self.gi_probe_decay,
        }
    }
}
