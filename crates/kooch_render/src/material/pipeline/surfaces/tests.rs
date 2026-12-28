use super::*;

#[test]
fn the_texture_budget_holds() {
    let check = |count: u32| {
        let source: String = (0..count)
            .map(|i| format!("var t{i}: texture_2d<f32>;\n"))
            .collect();
        let shader = Shader::parse(&source).unwrap();
        let limits = wgpu::Limits {
            max_sampled_textures_per_shader_stage: 16,
            ..Default::default()
        };
        SurfaceSource::new(&shader, 0).check(&limits)
    };
    // Past the budget the refusal is the count's; within it, only the missing `surface`.
    assert!(check(9).unwrap_err().contains("9 textures"));
    assert!(!check(8).unwrap_err().contains("8 textures"));
}
