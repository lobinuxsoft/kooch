use super::{FIELD, HARDWARE, TABLES};

/// A WGSL error surfaces only when the GI first runs, as a panic in the editor.
#[test]
fn shader_validates() {
    for source in [TABLES, FIELD, HARDWARE] {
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
