//! Overrides read from the environment, to measure what a setting costs (#1861).

/// `KOOCH_SHADOWS=off`, read once: every shadow off whatever the asset says, to measure what they
/// cost (#1861).
pub(super) fn shadows_off_by_environment() -> bool {
    static OFF: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *OFF.get_or_init(|| {
        let off = std::env::var("KOOCH_SHADOWS").is_ok_and(|value| value.trim() == "off");
        if off {
            tracing::info!(target: "kooch_render::settings", "KOOCH_SHADOWS=off: no light casts a shadow");
        }
        off
    })
}

/// `KOOCH_SHADOW_SOFTNESS=<n>`, read once: the page shadows' filter footprint instead of the
/// asset's, to measure what the softness costs (#1861).
pub(super) fn softness_from_environment() -> Option<u32> {
    static SOFTNESS: std::sync::OnceLock<Option<u32>> = std::sync::OnceLock::new();
    *SOFTNESS.get_or_init(|| {
        let softness = std::env::var("KOOCH_SHADOW_SOFTNESS").ok()?.trim().parse().ok();
        if let Some(value) = softness {
            tracing::info!(target: "kooch_render::settings", "KOOCH_SHADOW_SOFTNESS={value}: page shadows filter with this footprint");
        }
        softness
    })
}
