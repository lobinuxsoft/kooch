//! `MaterialTexturePool` — GPU-resident texture store keyed by asset [`Guid`], plus the
//! per-material bind group the two-pass material shader consumes.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Instant;

use kooch_core::Guid;
use kooch_core::gif::GifFrames;

use super::TextureDefault;
use super::surface_layout::{SAMPLER_BINDING, texture_binding, texture_layout};
use super::values::TextureRef;
use crate::texture::{GpuTexture, Image, ImageFormat, Mipmapper};
use crate::video::{VideoConverter, VideoPlanes, VideoTarget};

/// The hardware minimum, which means the feature is off.
pub const NO_ANISOTROPY: u16 = 1;

/// One layer of an array as it was built: its texture, and how often that had been reimported.
pub(super) type LayerStamp = (Option<Guid>, u64);

/// A one-pixel texture, seen as a texture and as an array of one.
struct Fallback {
    texture: GpuTexture,
    layered: wgpu::TextureView,
}

impl Fallback {
    fn new(device: &wgpu::Device, queue: &wgpu::Queue, rgba: [u8; 4]) -> Self {
        let image = Image::solid_color(rgba, ImageFormat::Rgba8Unorm);
        let texture = GpuTexture::upload(device, queue, &image);
        let layered = texture.texture.create_view(&wgpu::TextureViewDescriptor {
            dimension: Some(wgpu::TextureViewDimension::D2Array),
            ..Default::default()
        });
        Self { texture, layered }
    }

    fn view(&self, shape: wgpu::TextureViewDimension) -> &wgpu::TextureView {
        match shape {
            wgpu::TextureViewDimension::D2Array => &self.layered,
            _ => &self.texture.view,
        }
    }
}

/// GPU texture registry + per-material bind group factory.
pub struct MaterialTexturePool {
    /// Each material slot's texture group, kept between frames (#1869).
    kept: kooch_core::gpu::KeptGroups,
    textures: HashMap<Guid, GpuTexture>,
    /// Each texture's mean colour, kept past its sweep: a material out of view still bounces it.
    means: HashMap<Guid, [f32; 3]>,
    white: Fallback,
    black: Fallback,
    normal: Fallback,
    /// What each array was built from, so a changed layer builds it again.
    arrays: HashMap<Guid, Vec<LayerStamp>>,
    /// The frame each uploaded texture was last asked for. See [`Self::sweep`].
    asked: HashMap<Guid, u32>,
    /// Counts up for the life of the process, bumped once per sweep.
    frame: u32,
    sampler: wgpu::Sampler,
    anisotropy: u16,
    /// Group 4 by the views it binds: surfaces that declare alike share one.
    layouts: Mutex<HashMap<Vec<wgpu::TextureViewDimension>, wgpu::BindGroupLayout>>,
    /// Owned here because it caches a render pipeline per format, and
    /// this is the one place textures are uploaded from.
    mipmapper: Mipmapper,
    /// Each animated texture's frames, when it started and the frame it shows (#1793).
    playing: HashMap<Guid, (Arc<GifFrames>, Instant, usize)>,
    /// Each video texture's player and its last frame's planes.
    videos: HashMap<Guid, (kooch_video::Player, Option<VideoPlanes>)>,
    converter: VideoConverter,
}

impl MaterialTexturePool {
    /// Builds the pool with the three 1×1 fallbacks and a filtering sampler. White and black read the
    /// same in sRGB and linear.
    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue) -> Self {
        let solid = |rgba| Fallback::new(device, queue, rgba);

        let sampler = create_sampler(device, NO_ANISOTROPY);

        Self {
            kept: Default::default(),
            asked: HashMap::new(),
            frame: 0,
            textures: HashMap::new(),
            means: HashMap::new(),
            white: solid([255, 255, 255, 255]),
            black: solid([0, 0, 0, 255]),
            normal: solid([128, 128, 255, 255]),
            arrays: HashMap::new(),
            mipmapper: Mipmapper::new(device),
            playing: HashMap::new(),
            videos: HashMap::new(),
            converter: VideoConverter::new(device),
            sampler,
            anisotropy: NO_ANISOTROPY,
            layouts: Mutex::default(),
        }
    }

    /// Replaces the sampler with one taking `samples` along the long axis of a footprint, and
    /// reports whether anything changed.
    pub fn set_anisotropy(&mut self, device: &wgpu::Device, samples: u16) -> bool {
        let samples = samples.max(NO_ANISOTROPY);
        if samples == self.anisotropy {
            return false;
        }
        self.anisotropy = samples;
        self.sampler = create_sampler(device, samples);
        true
    }

    /// What the sampler currently takes.
    pub fn anisotropy(&self) -> u16 {
        self.anisotropy
    }

    /// Uploads `image` under `guid`, replacing any prior texture for that
    /// GUID (hot-reload friendly). Idempotent per content.
    pub fn register(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        guid: Guid,
        image: &Image,
    ) {
        let texture = GpuTexture::upload_with(device, queue, image, &mut self.mipmapper);
        self.textures.insert(guid, texture);
        self.means.insert(guid, image.mean());
        match &image.animation {
            Some(frames) => self
                .playing
                .insert(guid, (frames.clone(), Instant::now(), 0)),
            None => self.playing.remove(&guid),
        };
        match &image.video {
            Some(bytes) => self
                .videos
                .insert(guid, (kooch_video::Player::start(bytes.clone()), None)),
            None => self.videos.remove(&guid),
        };
    }

    /// Writes the frame due into each animated or video texture whose frame changed, and its mips
    /// again.
    pub fn advance(&mut self, device: &wgpu::Device, queue: &wgpu::Queue) {
        for (guid, (frames, start, shown)) in &mut self.playing {
            let due = frames.due(start.elapsed());
            let (Some(texture), Some(frame)) = (self.textures.get(guid), frames.frames.get(due))
            else {
                continue;
            };
            if due == *shown {
                continue;
            }
            *shown = due;
            texture.write_level0(queue, frame);
            if texture.texture.mip_level_count() > 1 {
                self.mipmapper.generate(device, queue, &texture.texture);
            }
        }
        let mut encoder = None;
        let mut drawn = Vec::new();
        for (guid, (player, planes)) in &mut self.videos {
            let (Some(texture), Some(picture)) = (self.textures.get(guid), player.due()) else {
                continue;
            };
            self.converter.upload(device, queue, planes, &picture);
            let Some(planes) = planes.as_ref() else {
                continue;
            };
            let encoder = encoder.get_or_insert_with(|| {
                device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
                    label: Some("material_videos"),
                })
            });
            let target = VideoTarget {
                texture: &texture.texture,
                origin: [0, 0],
                border: false,
                size: None,
            };
            self.converter.draw(device, queue, encoder, planes, target);
            drawn.push(*guid);
        }
        // Level 0 is written before the mips are made from it.
        if let Some(encoder) = encoder {
            queue.submit([encoder.finish()]);
        }
        for guid in drawn {
            if let Some(texture) = self.textures.get(&guid)
                && texture.texture.mip_level_count() > 1
            {
                self.mipmapper.generate(device, queue, &texture.texture);
            }
        }
    }

    /// Records this frame's ask and drops whatever has gone unasked for `max_age` frames.
    /// Returns the GUIDs dropped, so the caller can drop their decoded `Image`s too.
    ///
    /// 🔴 The age is what stops a texture being dropped and re-decoded every time a renderer
    /// blinks — the same defence the mesh sweep and the shadow page pool rely on.
    pub fn sweep(&mut self, asked: &HashSet<Guid>, max_age: u32) -> Vec<Guid> {
        self.frame = self.frame.wrapping_add(1);
        for guid in asked {
            self.asked.insert(*guid, self.frame);
        }
        let stale: Vec<Guid> = self
            .textures
            .keys()
            .filter(|guid| {
                let last = self.asked.get(*guid).copied().unwrap_or(0);
                self.frame.saturating_sub(last) > max_age
            })
            .copied()
            .collect();
        for guid in &stale {
            self.textures.remove(guid);
            self.asked.remove(guid);
            self.playing.remove(guid);
            self.videos.remove(guid);
            self.arrays.remove(guid);
        }
        stale
    }

    /// Drops the texture for `guid`, so the next sync uploads it again.
    pub fn evict(&mut self, guid: Guid) -> bool {
        self.playing.remove(&guid);
        self.videos.remove(&guid);
        self.arrays.remove(&guid);
        self.textures.remove(&guid).is_some()
    }

    /// Holds `texture` as the array `guid` names, built from `layers`. `None` is remembered too: a
    /// failed array is not built again, nor reported, until a layer changes.
    pub(super) fn register_array(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        guid: Guid,
        texture: Option<GpuTexture>,
        layers: Vec<LayerStamp>,
    ) {
        if let Some(texture) = texture {
            self.mipmapper.generate(device, queue, &texture.texture);
            self.textures.insert(guid, texture);
        }
        self.arrays.insert(guid, layers);
    }

    /// Whether `guid` holds an array built from exactly `layers`.
    pub(super) fn holds_array(&self, guid: Guid, layers: &[LayerStamp]) -> bool {
        self.arrays.get(&guid).is_some_and(|held| held == layers)
    }

    /// True if a texture is already uploaded for `guid`.
    pub fn contains(&self, guid: Guid) -> bool {
        self.textures.contains_key(&guid)
    }

    /// The mean colour of `guid`, once it has been uploaded; an animated one's first frame.
    pub fn mean(&self, guid: Guid) -> Option<[f32; 3]> {
        self.means.get(&guid).copied()
    }

    /// What every uploaded texture holds on the device, mips and fallbacks included.
    ///
    /// 🔴 Usually the largest thing the engine owns, and until #1586 it was reported as zero.
    pub fn device_bytes(&self) -> u64 {
        let fallbacks = [&self.white, &self.black, &self.normal].map(|f| &f.texture);
        self.textures
            .values()
            .chain(fallbacks)
            .map(|texture| kooch_core::gpu::texture_bytes(&texture.texture))
            .sum()
    }

    /// Number of registered (non-fallback) textures.
    pub fn len(&self) -> usize {
        self.textures.len()
    }

    /// Whether any non-fallback texture is registered.
    pub fn is_empty(&self) -> bool {
        self.textures.is_empty()
    }

    /// The texture `slot` names, or its fallback when unassigned or not uploaded yet.
    fn view_or_fallback(&self, slot: TextureRef) -> &wgpu::TextureView {
        let fallback = match slot.fallback {
            TextureDefault::White => &self.white,
            TextureDefault::Black => &self.black,
            TextureDefault::Normal => &self.normal,
        };
        slot.guid
            .and_then(|g| self.textures.get(&g))
            // A material can keep a plain texture on a parameter its shader made an array.
            .filter(|t| t.shape == slot.shape)
            .map(|t| &t.view)
            .unwrap_or_else(|| fallback.view(slot.shape))
    }

    /// The group for a material binding `textures`. Every texture binds something, so the shader
    /// samples all of them unconditionally.
    pub fn material_bind_group(
        &self,
        device: &wgpu::Device,
        // Which material slot this is: each keeps its own group (#1869).
        material: u32,
        textures: &[TextureRef],
    ) -> wgpu::BindGroup {
        let mut entries = vec![wgpu::BindGroupEntry {
            binding: SAMPLER_BINDING,
            resource: wgpu::BindingResource::Sampler(&self.sampler),
        }];
        entries.extend(
            (0u32..)
                .zip(textures)
                .map(|(index, &texture)| wgpu::BindGroupEntry {
                    binding: texture_binding(index),
                    resource: wgpu::BindingResource::TextureView(self.view_or_fallback(texture)),
                }),
        );
        let shapes: Vec<_> = textures.iter().map(|texture| texture.shape).collect();
        let mut layouts = self.layouts.lock().unwrap_or_else(PoisonError::into_inner);
        let layout = layouts
            .entry(shapes)
            .or_insert_with_key(|shapes| texture_layout(device, shapes.iter().copied()));
        self.kept.get_at(
            device,
            material,
            &wgpu::BindGroupDescriptor {
                label: Some("material_texture_bg"),
                layout,
                entries: &entries,
            },
        )
    }
}

#[cfg(test)]
mod tests;

/// The material sampler, at a given anisotropy.
fn create_sampler(device: &wgpu::Device, anisotropy: u16) -> wgpu::Sampler {
    device.create_sampler(&wgpu::SamplerDescriptor {
        label: Some("material_texture_sampler"),
        mag_filter: wgpu::FilterMode::Linear,
        min_filter: wgpu::FilterMode::Linear,
        mipmap_filter: wgpu::MipmapFilterMode::Linear,
        address_mode_u: wgpu::AddressMode::Repeat,
        address_mode_v: wgpu::AddressMode::Repeat,
        address_mode_w: wgpu::AddressMode::Repeat,
        anisotropy_clamp: anisotropy.max(NO_ANISOTROPY),
        ..Default::default()
    })
}
