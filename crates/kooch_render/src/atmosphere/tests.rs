use super::luts::{
    AERIAL_VIEW, AERIAL_VIEW_READS, AMBIENT, AMBIENT_READS, COMMON, MULTISCATTERING,
    MULTISCATTERING_READS, OUTPUT, SKY_VIEW, SKY_VIEW_READS, TRANSMITTANCE, TRANSMITTANCE_READS,
};
use super::sky::{RENDER_SKY, RENDER_SKY_READS, SCREEN, SHELL, SHELL_READS};
use super::uniforms::{
    AtmosphereSettings, AtmosphereUniform, LightsUniform, TransformsUniform, ViewUniform,
};

/// The raster passes' depth sits on binding 13 too, where the LUT passes write.
const PASSES: [(&str, &[u32], bool); 7] = [
    (TRANSMITTANCE, TRANSMITTANCE_READS, false),
    (MULTISCATTERING, MULTISCATTERING_READS, false),
    (SKY_VIEW, SKY_VIEW_READS, false),
    (AERIAL_VIEW, AERIAL_VIEW_READS, false),
    (AMBIENT, AMBIENT_READS, false),
    (RENDER_SKY, RENDER_SKY_READS, true),
    (SHELL, SHELL_READS, true),
];

fn validated(source: &str, raster: bool) -> (naga::Module, naga::valid::ModuleInfo) {
    let screen = if raster { SCREEN } else { "" };
    let module = naga::front::wgsl::parse_str(&format!("{COMMON}\n{screen}\n{source}"))
        .unwrap_or_else(|e| panic!("{}", e.emit_to_string(source)));
    let info = naga::valid::Validator::new(
        naga::valid::ValidationFlags::all(),
        naga::valid::Capabilities::all(),
    )
    .validate(&module)
    .expect("the atmosphere shaders should validate");
    (module, info)
}

#[test]
fn every_pass_validates() {
    for (source, _, raster) in PASSES {
        validated(source, raster);
    }
}

/// A binding a pass uses but does not bind fails pipeline creation; one it binds but does not use
/// is a sampled-and-storage conflict waiting for the next LUT that pass writes.
#[test]
fn each_pass_binds_what_it_reads() {
    for (source, reads, raster) in PASSES {
        let (module, info) = validated(source, raster);
        let main = module
            .entry_points
            .iter()
            .position(|e| e.name == "main")
            .expect("every pass has a main");
        let entry = info.get_entry_point(main);
        let mut used: Vec<u32> = module
            .global_variables
            .iter()
            .filter(|(handle, _)| !entry[*handle].is_empty())
            .filter_map(|(_, var)| var.binding.as_ref().map(|b| b.binding))
            .collect();
        used.sort_unstable();
        let mut expected = reads.to_vec();
        expected.push(OUTPUT);
        assert_eq!(used, expected, "{}", &source[..60]);
    }
}

/// The Rust mirrors have the shader's sizes, so no field lands at another offset.
#[test]
fn uniforms_match_the_shader() {
    let (module, _) = validated(TRANSMITTANCE, false);
    let size = |name: &str| {
        module
            .types
            .iter()
            .find(|(_, ty)| ty.name.as_deref() == Some(name))
            .map(|(_, ty)| ty.inner.size(module.to_ctx()) as usize)
            .unwrap_or_else(|| panic!("{name} is declared"))
    };
    assert_eq!(size("Atmosphere"), size_of::<AtmosphereUniform>());
    assert_eq!(size("AtmosphereSettings"), size_of::<AtmosphereSettings>());
    assert_eq!(size("AtmosphereTransforms"), size_of::<TransformsUniform>());
    assert_eq!(size("View"), size_of::<ViewUniform>());
    assert_eq!(size("Lights"), size_of::<LightsUniform>());
}
