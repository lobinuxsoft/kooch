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
    fill: Option<&mut FieldFill>,
    origin: DVec3,
    eye: DVec3,
) {
    let Some(settings) = resources.get::<GiSettings>().copied() else {
        return;
    };
    if !settings.enabled {
        resources.remove::<GiField>();
        return;
    }
    let Some(filler) = fill else {
        return;
    };
    let reach = f64::from(settings.field_reach.clamp(8.0, 256.0));
    if resources
        .get::<GiField>()
        .is_none_or(|f| f.reach() != reach)
    {
        filler.restart();
        resources.insert(GiField::new(device, reach));
    }
    if let Some(field) = resources.get::<GiField>() {
        filler.run(device, queue, runtime, field, origin + eye, origin);
    }
}
