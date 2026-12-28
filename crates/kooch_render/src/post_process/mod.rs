//! The post-process slot: one full-screen draw over the frame the camera produced (#1201).
//!
//! 🔴 It reads the finished colour and writes a target from the pool, which is then copied back. The
//! read and the write cannot be the same texture, and the pool is what hands out the second one
//! without allocating per frame.
//!
//! The shader is authored in the Shader Graph like a surface: same contract, same parameters, same
//! material. `kind: post_process` is what puts it here instead of on a mesh.

mod pipeline;
mod preview;
mod stack;
mod volumes;

use kooch_core::gpu::count::CountedRender as _;
use kooch_core::gpu::{TargetDesc, TargetPool};

use crate::material::{MaterialPipeline, ShaderKind, SurfaceSource, texture_shapes};
use crate::meshlet::validate_post;

pub use pipeline::PostUniforms;
pub use preview::{PostPreview, PreviewMaterials};
pub use stack::{StackTarget, active_stack, run_stack};

/// What a post-process draw needs from the frame around it.
pub struct PostFrame<'a> {
    pub device: &'a wgpu::Device,
    pub queue: &'a wgpu::Queue,
    pub encoder: &'a mut wgpu::CommandEncoder,
    pub targets: &'a mut TargetPool,
    /// The finished colour: read here, and written back at the end.
    pub scene: &'a wgpu::Texture,
    pub scene_view: &'a wgpu::TextureView,
    pub size: (u32, u32),
    pub time: f32,
    /// How much of the effect mixes over what it read, 0..1. Zero is caught before a pass opens.
    pub weight: f32,
}

/// One effect of the stack: its pipeline, the shader revision it was built from, and its uniforms.
struct Effect {
    revision: u64,
    pipeline: Option<wgpu::RenderPipeline>,
    uniforms: pipeline::Uniforms,
}

/// The slot, with a pipeline per effect it has shown.
pub struct PostPass {
    format: wgpu::TextureFormat,
    parts: pipeline::Parts,
    /// By material slot. CPU-side coordination, looked up once per effect per frame; a stack is a
    /// handful of entries, never a hot loop.
    effects: std::collections::HashMap<u32, Effect>,
    /// Why the last build failed, for the panel to show.
    refusal: Option<String>,
    /// Materials already complained about, so a frame-rate loop says each thing once.
    quiet: std::collections::HashSet<kooch_core::Guid>,
}

impl PostPass {
    pub fn new(device: &wgpu::Device, format: wgpu::TextureFormat) -> Self {
        Self {
            format,
            parts: pipeline::Parts::new(device),
            effects: std::collections::HashMap::new(),
            refusal: None,
            quiet: std::collections::HashSet::new(),
        }
    }

    /// The colour format its pipelines are built for.
    pub fn format(&self) -> wgpu::TextureFormat {
        self.format
    }

    /// Why the shader did not compile, if it did not.
    pub fn refusal(&self) -> Option<&str> {
        self.refusal.as_deref()
    }

    /// Says why an effect in the stack drew nothing, once per material.
    ///
    /// 🔴 Every way this can fail used to be a silent `return false`, which is why a post-process
    /// dead in a build looked identical to a scene that asked for none (#1312).
    fn refuse(&mut self, material: kooch_core::Guid, why: &str) {
        if self.quiet.insert(material) {
            tracing::warn!(
                target: "kooch_render::post_process",
                material = %material,
                "a post-process effect drew nothing: {why}",
            );
        }
    }

    /// Runs the material's post-process over `frame.scene`. `false` when there is nothing to run —
    /// no material, a material without a `post_process` shader, or one that does not compile.
    ///
    /// The frame costs nothing when this returns `false`: no target is acquired and no pass opened.
    pub fn apply(
        &mut self,
        frame: PostFrame<'_>,
        materials: &MaterialPipeline,
        material: kooch_core::Guid,
    ) -> bool {
        if frame.weight <= 0.0 {
            return false;
        }
        let Some(slot) = materials.lookup(material) else {
            self.refuse(
                material,
                "the material is not registered in the MaterialPipeline",
            );
            return false;
        };
        let Some((_, surface)) = materials.slot_surface(slot) else {
            self.refuse(
                material,
                "the material names no shader, or its shader has not loaded",
            );
            return false;
        };
        if !self.ensure_pipeline(frame.device, slot, surface) {
            let why = self
                .refusal
                .clone()
                .unwrap_or_else(|| "its shader did not compile".to_owned());
            self.refuse(material, &why);
            return false;
        }
        let Some(effect) = self.effects.get(&slot) else {
            self.refuse(material, "the slot has no effect after building one");
            return false;
        };
        let Some(pipeline) = effect.pipeline.as_ref() else {
            self.refuse(material, "the effect has no pipeline");
            return false;
        };
        self.quiet.remove(&material);

        // Same size and format as what it reads, so the copy back is a plain texture copy.
        let desc = TargetDesc::attachment(frame.size, self.format).with_usage(
            wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::COPY_SRC,
        );
        let target = frame.targets.acquire("post_process", desc);
        let Some(view) = frame.targets.view(target).cloned() else {
            return false;
        };

        self.parts.write_uniforms(
            frame.queue,
            &effect.uniforms,
            PostUniforms {
                resolution: [frame.size.0 as f32, frame.size.1 as f32],
                time: frame.time,
                material_id: slot,
                weight: frame.weight,
            },
        );
        let groups = self.parts.bind_groups(
            frame.device,
            &effect.uniforms,
            frame.scene_view,
            materials.pool(),
            materials.texture_pool(),
            &materials.slot_texture_refs(slot),
        );

        {
            let mut pass = frame
                .encoder
                .begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("post_process"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &view,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    depth_stencil_attachment: None,
                    timestamp_writes: None,
                    occlusion_query_set: None,
                    multiview_mask: None,
                });
            pass.set_pipeline(pipeline);
            for (index, group) in groups.iter().enumerate() {
                pass.set_bind_group(index as u32, group, &[]);
            }
            pass.draw_counted(0..3, 0..1);
        }

        if let Some(texture) = frame.targets.texture(target) {
            frame.encoder.copy_texture_to_texture(
                texture.as_image_copy(),
                frame.scene.as_image_copy(),
                wgpu::Extent3d {
                    width: frame.size.0.max(1),
                    height: frame.size.1.max(1),
                    depth_or_array_layers: 1,
                },
            );
        }
        frame.targets.release(target);
        true
    }

    /// Builds the pipeline for `surface` when this effect has none for its revision. `false` when
    /// the shader is not a post-process or does not compile — the refusal is kept for the panel.
    fn ensure_pipeline(
        &mut self,
        device: &wgpu::Device,
        slot: u32,
        surface: &SurfaceSource,
    ) -> bool {
        if let Some(effect) = self.effects.get(&slot)
            && effect.revision == surface.revision
        {
            return effect.pipeline.is_some();
        }
        let pipeline = self.build(device, surface);
        let uniforms = match self.effects.remove(&slot) {
            Some(effect) => effect.uniforms,
            None => self.parts.uniforms(device),
        };
        let built = pipeline.is_some();
        self.effects.insert(
            slot,
            Effect {
                revision: surface.revision,
                pipeline,
                uniforms,
            },
        );
        built
    }

    fn build(
        &mut self,
        device: &wgpu::Device,
        surface: &SurfaceSource,
    ) -> Option<wgpu::RenderPipeline> {
        if surface.kind != ShaderKind::PostProcess {
            // Not a post-process shader: an ordinary material put in the stack by mistake.
            self.refusal = Some(format!(
                "its shader is {:?}, not post_process",
                surface.kind
            ));
            return None;
        }
        // 🔴 Checked before a pipeline is built from it: a broken edit has to read as a message in
        // the panel, never as a wgpu validation panic.
        if let Err(why) = validate_post(&surface.params_wgsl, &surface.source) {
            // Once per revision: `ensure_pipeline` only rebuilds when the source moved.
            tracing::error!(
                target: "kooch_render::material::shader",
                "post-process shader does not compile — {why}",
            );
            self.refusal = Some(why);
            return None;
        }
        self.refusal = None;
        Some(self.parts.build(
            device,
            self.format,
            texture_shapes(&surface.params),
            &surface.params_wgsl,
            &surface.source,
        ))
    }
}

#[cfg(test)]
mod tests;
