use super::{COMMON, DENOISE, DEPTH, TEMPORAL, TRACE};

/// A WGSL error surfaces only when AO is first enabled, as a panic in the editor.
#[test]
fn shader_validates() {
    for source in [DEPTH, TRACE, DENOISE, TEMPORAL] {
        let source = format!("{COMMON}\n{source}");
        let module = naga::front::wgsl::parse_str(&source).expect("the AO shaders should parse");
        let mut validator = naga::valid::Validator::new(
            naga::valid::ValidationFlags::all(),
            naga::valid::Capabilities::all(),
        );
        validator
            .validate(&module)
            .expect("the AO shaders should validate");
    }
}
