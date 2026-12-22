//! The short-range occlusion's settings (#2162): defaults, ranges, and the mapping to the frame's.

use super::RenderSettings;

pub(super) fn default_ao_radius() -> f32 {
    crate::ao::AoSettings::default().radius
}

pub(super) fn default_ao_thickness() -> f32 {
    crate::ao::AoSettings::default().thickness
}

pub(super) fn default_ao_bounce() -> f32 {
    crate::ao::AoSettings::default().bounce
}

pub(super) const AO_BOUNCE_RANGE: kooch_ecs::reflect::FieldRange = kooch_ecs::reflect::FieldRange {
    min: 0.0,
    max: 2.0,
    step: 0.05,
};

pub(super) fn default_ao_quality() -> u32 {
    crate::ao::AoSettings::default().quality
}

pub(super) const AO_RADIUS_RANGE: kooch_ecs::reflect::FieldRange = kooch_ecs::reflect::FieldRange {
    min: 0.1,
    max: 10.0,
    step: 0.1,
};

pub(super) const AO_THICKNESS_RANGE: kooch_ecs::reflect::FieldRange =
    kooch_ecs::reflect::FieldRange {
        min: 0.05,
        max: 4.0,
        step: 0.05,
    };

pub(super) const AO_QUALITY_CHOICES: &[kooch_ecs::reflect::FieldChoice] = &[
    kooch_ecs::reflect::FieldChoice {
        label: "Low",
        value: 0,
    },
    kooch_ecs::reflect::FieldChoice {
        label: "Medium",
        value: 1,
    },
    kooch_ecs::reflect::FieldChoice {
        label: "High",
        value: 2,
    },
    kooch_ecs::reflect::FieldChoice {
        label: "Ultra",
        value: 3,
    },
];

impl RenderSettings {
    /// The short-range occlusion, as the frame wants it.
    pub fn ao(&self) -> crate::ao::AoSettings {
        crate::ao::AoSettings {
            enabled: self.ao_enabled,
            radius: self.ao_radius,
            thickness: self.ao_thickness,
            quality: self.ao_quality,
            bounce: self.ao_bounce,
        }
    }
}
