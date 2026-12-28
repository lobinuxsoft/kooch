//! Group 4 as each surface declares it (#2047): its textures in declaration order around the
//! sampler, so a layout is as wide as its shader and no wider.

use super::shader::ShaderParam;

/// The sampler's place in group 4. Fixed, so a texture's binding depends on its order alone.
pub const SAMPLER_BINDING: u32 = 3;

/// Where the material's textures sit among a pipeline's groups.
const TEXTURE_GROUP: usize = 4;

/// Sampled textures the shading frames bind for themselves: the visibility buffer and depth, plus
/// the lights' shadow maps, occlusion and environment.
pub const ENGINE_TEXTURES: u32 = 8;

/// The group-4 binding of the `index`-th texture a surface declares.
pub const fn texture_binding(index: u32) -> u32 {
    if index < SAMPLER_BINDING {
        index
    } else {
        index + 1
    }
}

/// How many textures one surface may declare on a device with `limits`.
pub fn texture_budget(limits: &wgpu::Limits) -> u32 {
    let sampled = limits
        .max_sampled_textures_per_shader_stage
        .saturating_sub(ENGINE_TEXTURES);
    // The sampler takes one binding of the group.
    sampled.min(limits.max_bindings_per_bind_group.saturating_sub(1))
}

/// The view each declared texture binds, in group order.
pub fn texture_shapes(
    params: &[ShaderParam],
) -> impl Iterator<Item = wgpu::TextureViewDimension> + '_ {
    params.iter().filter_map(|param| param.kind.shape())
}

/// Group 4 for a surface binding `shapes`.
pub fn texture_layout(
    device: &wgpu::Device,
    shapes: impl IntoIterator<Item = wgpu::TextureViewDimension>,
) -> wgpu::BindGroupLayout {
    let entry = |binding, ty| wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::FRAGMENT | wgpu::ShaderStages::COMPUTE,
        ty,
        count: None,
    };
    let mut entries = vec![entry(
        SAMPLER_BINDING,
        wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
    )];
    entries.extend((0u32..).zip(shapes).map(|(index, view_dimension)| {
        entry(
            texture_binding(index),
            wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: true },
                view_dimension,
                multisampled: false,
            },
        )
    }));
    device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("material_texture_bgl"),
        entries: &entries,
    })
}

/// What a pass binds around a surface's own textures; [`Self::of`] closes it for one surface.
pub struct SurfaceLayout {
    label: &'static str,
    groups: Vec<wgpu::BindGroupLayout>,
    immediates: u32,
}

impl SurfaceLayout {
    /// `groups` in order, without the textures' own.
    pub fn new(label: &'static str, groups: &[&wgpu::BindGroupLayout], immediates: u32) -> Self {
        debug_assert!(groups.len() >= TEXTURE_GROUP);
        Self {
            label,
            groups: groups.iter().map(|&group| group.clone()).collect(),
            immediates,
        }
    }

    /// The pipeline layout for a surface binding `shapes`.
    pub fn of(
        &self,
        device: &wgpu::Device,
        shapes: impl IntoIterator<Item = wgpu::TextureViewDimension>,
    ) -> wgpu::PipelineLayout {
        let textures = texture_layout(device, shapes);
        let mut groups: Vec<Option<&wgpu::BindGroupLayout>> =
            self.groups.iter().map(Some).collect();
        groups.insert(TEXTURE_GROUP, Some(&textures));
        device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some(self.label),
            bind_group_layouts: &groups,
            immediate_size: self.immediates,
        })
    }
}
