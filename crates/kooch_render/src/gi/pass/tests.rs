use super::SOURCE;

/// A WGSL error surfaces only when the debug view is first picked, as a panic in the editor.
#[test]
fn shader_validates() {
    let module = naga::front::wgsl::parse_str(SOURCE).expect("gi_surfels.wgsl should parse");
    let mut validator = naga::valid::Validator::new(
        naga::valid::ValidationFlags::all(),
        naga::valid::Capabilities::all(),
    );
    validator
        .validate(&module)
        .expect("gi_surfels.wgsl should validate");
}
