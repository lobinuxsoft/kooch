use super::{FILTER, HARDWARE, SOURCE};

/// A WGSL error surfaces only when the debug view is first picked, as a panic in the editor.
#[test]
fn shader_validates() {
    let terrain = include_str!("../../../shaders/gi_terrain_blas.wgsl");
    for source in [SOURCE, HARDWARE, FILTER, terrain] {
        let module = naga::front::wgsl::parse_str(source).expect("the GI shaders should parse");
        let mut validator = naga::valid::Validator::new(
            naga::valid::ValidationFlags::all(),
            naga::valid::Capabilities::all(),
        );
        validator
            .validate(&module)
            .expect("the GI shaders should validate");
    }
}
