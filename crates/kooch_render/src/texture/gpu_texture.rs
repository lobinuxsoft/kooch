//! GPU-resident texture wrapper.

use super::asset::Image;
use super::mipmap::{Mipmapper, level_count};

/// GPU texture: device texture + default 2D view + descriptor metadata.
pub struct GpuTexture {
    pub texture: wgpu::Texture,
    pub view: wgpu::TextureView,
    pub size: wgpu::Extent3d,
    pub format: wgpu::TextureFormat,
    /// How a shader reads it: one texture, or an array.
    pub shape: wgpu::TextureViewDimension,
}

impl GpuTexture {
    /// Uploads `image` to a freshly allocated GPU texture, **without a mip chain** whatever the
    /// image asks for.
    pub fn upload(device: &wgpu::Device, queue: &wgpu::Queue, image: &Image) -> Self {
        Self::allocate(device, queue, image, 1)
    }

    /// Uploads `image` and builds its mip chain if `image.mipmaps`.
    pub fn upload_with(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        image: &Image,
        mipmapper: &mut Mipmapper,
    ) -> Self {
        let levels = if image.mipmaps {
            level_count(image.width, image.height)
        } else {
            1
        };
        let texture = Self::allocate(device, queue, image, levels);
        mipmapper.generate(device, queue, &texture.texture);
        texture
    }

    /// An empty array of `size.depth_or_array_layers` layers, a mip chain each.
    pub fn array(device: &wgpu::Device, size: wgpu::Extent3d, format: wgpu::TextureFormat) -> Self {
        let levels = level_count(size.width, size.height);
        Self::empty(
            device,
            size,
            format,
            levels,
            wgpu::TextureViewDimension::D2Array,
        )
    }

    /// Overwrites level 0 with `rgba`, the texture's size; a short buffer is ignored.
    pub fn write_level0(&self, queue: &wgpu::Queue, rgba: &[u8]) {
        self.write_layer(queue, 0, rgba);
    }

    /// Overwrites `layer`'s level 0 with `rgba`, a layer's size; a short buffer is ignored.
    pub fn write_layer(&self, queue: &wgpu::Queue, layer: u32, rgba: &[u8]) {
        let bytes_per_row = self.size.width * 4;
        if rgba.len() < (bytes_per_row * self.size.height) as usize {
            return;
        }
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &self.texture,
                mip_level: 0,
                origin: wgpu::Origin3d {
                    z: layer,
                    ..wgpu::Origin3d::ZERO
                },
                aspect: wgpu::TextureAspect::All,
            },
            rgba,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(bytes_per_row),
                rows_per_image: Some(self.size.height),
            },
            wgpu::Extent3d {
                depth_or_array_layers: 1,
                ..self.size
            },
        );
    }

    fn allocate(device: &wgpu::Device, queue: &wgpu::Queue, image: &Image, levels: u32) -> Self {
        let size = wgpu::Extent3d {
            width: image.width,
            height: image.height,
            depth_or_array_layers: 1,
        };
        let texture = Self::empty(
            device,
            size,
            image.format.wgpu(),
            levels.max(1),
            wgpu::TextureViewDimension::D2,
        );
        texture.write_level0(queue, &image.data);
        texture
    }

    fn empty(
        device: &wgpu::Device,
        size: wgpu::Extent3d,
        format: wgpu::TextureFormat,
        levels: u32,
        shape: wgpu::TextureViewDimension,
    ) -> Self {
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("texture"),
            size,
            mip_level_count: levels,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            // RENDER_ATTACHMENT only matters to the levels above zero, and it is requested
            // unconditionally.
            usage: wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::COPY_DST
                | wgpu::TextureUsages::COPY_SRC
                | wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        });
        let view = texture.create_view(&wgpu::TextureViewDescriptor {
            dimension: Some(shape),
            ..Default::default()
        });
        Self {
            texture,
            view,
            size,
            format,
            shape,
        }
    }
}
