//! The block atlas: one `R16Float` 3D texture whose tiles are the pool's slots, shared by every
//! planet, and an `R32Uint` twin of it holding each sample's material (#1951). A slot's tile never
//! moves, so a resident block is written once: the atlas grows along Z, the last axis a slot
//! decodes, so a bigger one keeps every tile where it was (#2073).

use glam::UVec3;

use super::TILE_SAMPLES;
use kooch_world::voxel::POOL_TEXTURE_FORMAT;

/// Tiles along X and Y; Z grows with the capacity.
const TILES_ACROSS: u32 = 32;

/// A sample's four strongest layers, packed: four ids of 5 bits, then three weights of 4 bits; the
/// fourth weight is what the others leave of 1.
pub const MATERIAL_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::R32Uint;

pub struct BlockAtlas {
    texture: wgpu::Texture,
    view: wgpu::TextureView,
    material: wgpu::Texture,
    material_view: wgpu::TextureView,
    tiles: UVec3,
}

impl BlockAtlas {
    /// Room for `capacity` blocks, rounded up to whole layers of 32 × 32 tiles.
    pub fn new(device: &wgpu::Device, capacity: u32) -> Self {
        let tiles = tiles_for(capacity.min(max_blocks(device)));
        let size = tiles * TILE_SAMPLES;
        let create = |label, format| {
            device.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size: wgpu::Extent3d {
                    width: size.x,
                    height: size.y,
                    depth_or_array_layers: size.z,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D3,
                format,
                usage: wgpu::TextureUsages::STORAGE_BINDING
                    | wgpu::TextureUsages::TEXTURE_BINDING
                    | wgpu::TextureUsages::COPY_SRC
                    | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            })
        };
        let texture = create("kooch_terrain::atlas", POOL_TEXTURE_FORMAT);
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        let material = create("kooch_terrain::atlas::material", MATERIAL_FORMAT);
        let material_view = material.create_view(&wgpu::TextureViewDescriptor::default());
        Self {
            texture,
            view,
            material,
            material_view,
            tiles,
        }
    }

    /// Grows to hold `capacity` blocks, copying every tile on the queue; false at the ceiling.
    pub fn grow(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, capacity: u32) -> bool {
        if capacity <= self.capacity() {
            return true;
        }
        if capacity > max_blocks(device) {
            return false;
        }
        let size = self.tiles * TILE_SAMPLES;
        self.replace(device, queue, Self::new(device, capacity), size);
        true
    }

    /// Drops every tile from `capacity` on, none of which a block may hold any more (#2078).
    pub fn shrink(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, capacity: u32) {
        if capacity >= self.capacity() {
            return;
        }
        let kept = Self::new(device, capacity);
        let size = kept.tiles * TILE_SAMPLES;
        self.replace(device, queue, kept, size);
    }

    /// Becomes `next`, carrying the first `size` texels of each axis.
    fn replace(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, next: Self, size: UVec3) {
        let extent = wgpu::Extent3d {
            width: size.x,
            height: size.y,
            depth_or_array_layers: size.z,
        };
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("kooch_terrain::atlas::resize"),
        });
        for (from, to) in [
            (&self.texture, &next.texture),
            (&self.material, &next.material),
        ] {
            encoder.copy_texture_to_texture(from.as_image_copy(), to.as_image_copy(), extent);
        }
        queue.submit([encoder.finish()]);
        *self = next;
    }

    /// The most blocks the device's 3D textures can hold.
    pub fn ceiling(device: &wgpu::Device) -> u32 {
        max_blocks(device)
    }

    /// Tiles per axis.
    pub fn tiles(&self) -> UVec3 {
        self.tiles
    }

    /// Blocks it holds.
    pub fn capacity(&self) -> u32 {
        self.tiles.x * self.tiles.y * self.tiles.z
    }

    /// First texel of a slot's tile; the generation shader decodes slots the same way.
    pub fn corner(&self, slot: u32) -> UVec3 {
        let tile = UVec3::new(
            slot % self.tiles.x,
            (slot / self.tiles.x) % self.tiles.y,
            slot / (self.tiles.x * self.tiles.y),
        );
        tile * TILE_SAMPLES
    }

    pub fn texture(&self) -> &wgpu::Texture {
        &self.texture
    }

    pub fn view(&self) -> &wgpu::TextureView {
        &self.view
    }

    pub fn material(&self) -> &wgpu::Texture {
        &self.material
    }

    pub fn material_view(&self) -> &wgpu::TextureView {
        &self.material_view
    }
}

/// Blocks in one layer of tiles along Z: what the atlas grows by.
pub const LAYER: u32 = TILES_ACROSS * TILES_ACROSS;

fn tiles_for(capacity: u32) -> UVec3 {
    UVec3::new(TILES_ACROSS, TILES_ACROSS, capacity.div_ceil(LAYER).max(1))
}

fn max_blocks(device: &wgpu::Device) -> u32 {
    device.limits().max_texture_dimension_3d / TILE_SAMPLES * LAYER
}
