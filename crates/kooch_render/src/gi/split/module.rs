//! The probes' shader module, and the one place its loops go without wgpu's guards.

/// What builds the probe tables, the same with any rays.
const TABLES: &str = concat!(
    include_str!("../../../shaders/octahedral.wgsl"),
    include_str!("../../../shaders/gi_split.wgsl"),
    include_str!("../../../shaders/gi_split_tile.wgsl"),
    include_str!("../../../shaders/gi_split_table.wgsl"),
);

/// What reads the tables once built, with `$rays` for how a ray finds its hit.
macro_rules! readers {
    ($enable:expr, $rays:literal) => {
        concat!(
            $enable,
            include_str!("../../../shaders/gi_instance.wgsl"),
            include_str!("../../../shaders/octahedral.wgsl"),
            include_str!("../../../shaders/gi_split.wgsl"),
            include_str!("../../../shaders/gi_split_tile.wgsl"),
            include_str!("../../../shaders/gi_split_find.wgsl"),
            include_str!("../../../shaders/gi_split_map.wgsl"),
            include_str!("../../../shaders/gi_split_extra.wgsl"),
            include_str!("../../../shaders/gi_split_rays.wgsl"),
            include_str!("../../../shaders/gi_split_hit.wgsl"),
            include_str!("../../../shaders/gi_split_light.wgsl"),
            include_str!("../../../shaders/gi_split_merge.wgsl"),
            include_str!("../../../shaders/gi_split_gather.wgsl"),
            include_str!("../../../shaders/gi_split_paint.wgsl"),
            include_str!("../../../shaders/gi_terrain.wgsl"),
            include_str!("../../../../kooch_lighting/shaders/page_table.wgsl"),
            include_str!("../../../shaders/gi_pages.wgsl"),
            include_str!($rays),
        )
    };
}
const FIELD: &str = readers!("", "../../../shaders/gi_rays_field.wgsl");
/// With hardware rays: compiled only on a device that has them.
const HARDWARE: &str = readers!(
    include_str!("../../../shaders/gi_rays_enable.wgsl"),
    "../../../shaders/gi_rays_hardware.wgsl"
);

/// The two modules for a device, with or without ray queries: the tables' and their readers'.
pub(super) fn modules(device: &wgpu::Device, hardware: bool) -> [wgpu::ShaderModule; 2] {
    let readers = if hardware { HARDWARE } else { FIELD };
    [
        unguarded(device, "gi_split_tables", TABLES),
        unguarded(device, "gi_split", readers),
    ]
}

/// wgpu counts every loop's turns so that none hangs the device: an eighth of these passes' time.
#[allow(unsafe_code)]
fn unguarded(device: &wgpu::Device, label: &str, source: &str) -> wgpu::ShaderModule {
    let desc = wgpu::ShaderModuleDescriptor {
        label: Some(label),
        source: wgpu::ShaderSource::Wgsl(source.into()),
    };
    let mut checks = wgpu::ShaderRuntimeChecks::checked();
    checks.force_loop_bounding = false;
    // SAFETY: only this file's sources come here, and every loop in them ends by itself: each counts
    // to a constant or to a size in the frame's uniform, and `ray_light_to`'s moves on a stage a
    // turn. The other checks stay.
    unsafe { device.create_shader_module_trusted(desc, checks) }
}

#[cfg(test)]
mod tests;
