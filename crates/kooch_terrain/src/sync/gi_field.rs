//! Keeps the GI field (#2158) around the first viewer: made at the reach the GI settings name,
//! remade when that changes, filled from the runtime's committed tree.

use glam::DVec3;
use kooch_core::resource::Resources;
use kooch_render::gi::{GiField, GiSettings};

use crate::runtime::{FieldFill, Runtime};

/// Fills the field around render-space `eye`; a fill that does not compile leaves the field unfed,
/// and the GI's off-screen rays read the sky past the screen.
pub(super) fn fill(
    resources: &mut Resources,
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    runtime: &Runtime,
    fill: &mut Option<FieldFill>,
    origin: DVec3,
    eye: DVec3,
) {
    let Some(settings) = resources.get::<GiSettings>().copied() else {
        return;
    };
    if !settings.enabled {
        *fill = None;
        resources.remove::<GiField>();
        return;
    }
    if fill.is_none() {
        match FieldFill::new(device) {
            Ok(made) => *fill = Some(made),
            Err(why) => {
                tracing::error!(target: "kooch_terrain", "gi field unavailable:\n{why}");
                return;
            }
        }
    }
    let Some(filler) = fill.as_mut() else {
        return;
    };
    let reach = f64::from(settings.field_reach.clamp(8.0, 256.0));
    if resources
        .get::<GiField>()
        .is_none_or(|f| f.reach() != reach)
    {
        // A new field holds nothing: the fill starts every window over.
        *filler = match FieldFill::new(device) {
            Ok(made) => made,
            Err(why) => {
                tracing::error!(target: "kooch_terrain", "gi field unavailable:\n{why}");
                return;
            }
        };
        resources.insert(GiField::new(device, reach));
    }
    if let Some(field) = resources.get::<GiField>() {
        filler.run(device, queue, runtime, field, origin + eye, origin);
    }
}
