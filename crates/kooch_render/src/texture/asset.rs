//! `Image` — CPU-side texture asset.

/// Pixel format hint accompanying the raw bytes. Mirrors the subset of `wgpu::TextureFormat` we
/// actually decode in PR-1. Compressed formats (BC7, ASTC, ETC2) and HDR (`Rgba16Float`,
/// `Rgba32Float`) arrive with the KTX2 loader follow-up.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImageFormat {
    /// 8-bit per channel sRGB (color textures: albedo, emissive).
    Rgba8UnormSrgb,
    /// 8-bit per channel linear (data textures: normal, metal/rough, AO).
    Rgba8Unorm,
}

impl ImageFormat {
    /// Maps to the matching `wgpu::TextureFormat` for upload.
    pub fn wgpu(self) -> wgpu::TextureFormat {
        match self {
            ImageFormat::Rgba8UnormSrgb => wgpu::TextureFormat::Rgba8UnormSrgb,
            ImageFormat::Rgba8Unorm => wgpu::TextureFormat::Rgba8Unorm,
        }
    }

    /// Bytes per pixel — used when computing row strides for upload.
    pub fn bytes_per_pixel(self) -> u32 {
        match self {
            ImageFormat::Rgba8UnormSrgb | ImageFormat::Rgba8Unorm => 4,
        }
    }
}

/// Pixels [`Image::mean`] reads at most, which leaves it within a hundredth.
const MEAN_PIXELS: usize = 16_384;
/// A prime near 2³² over the golden ratio: the pixels read spread over rows and columns alike.
const MEAN_STEP: u64 = 2_654_435_761;

/// CPU-side image data: tightly packed RGBA8 pixel array + dimensions + format hint.
#[derive(Debug, Clone)]
pub struct Image {
    /// Raw bytes, row-major, no padding. Length = `width * height *
    /// format.bytes_per_pixel()`.
    pub data: Vec<u8>,
    /// Pixel width.
    pub width: u32,
    /// Pixel height.
    pub height: u32,
    /// Format hint used at upload time.
    pub format: ImageFormat,
    /// Whether the upload builds a mip chain (#481's prerequisite).
    pub mipmaps: bool,
    /// An animated GIF's frames; `data` is the first (#1793).
    pub animation: Option<std::sync::Arc<kooch_core::gif::GifFrames>>,
    /// A video's WebM bytes; `data` is its first frame (#1793).
    pub video: Option<std::sync::Arc<[u8]>>,
}

impl Image {
    /// Builds an image from raw RGBA8 bytes. Caller asserts
    /// `data.len() == width * height * 4`.
    pub fn from_rgba8(data: Vec<u8>, width: u32, height: u32, format: ImageFormat) -> Self {
        debug_assert_eq!(
            data.len(),
            (width as usize) * (height as usize) * format.bytes_per_pixel() as usize,
            "Image data length must match width * height * bytes_per_pixel",
        );
        Self {
            data,
            width,
            height,
            format,
            mipmaps: true,
            animation: None,
            video: None,
        }
    }

    /// The same image, with the chain turned off.
    pub fn without_mipmaps(mut self) -> Self {
        self.mipmaps = false;
        self
    }

    /// 1×1 image of `[r, g, b, a]`. Useful as a default / placeholder
    /// (white for albedo, [128, 128, 255, 255] for normal, etc.) so
    /// shaders never branch on missing-texture path.
    pub fn solid_color(rgba: [u8; 4], format: ImageFormat) -> Self {
        Self {
            data: rgba.to_vec(),
            width: 1,
            height: 1,
            format,
            // A 1x1 image has exactly one level by definition, and
            // saying so here keeps the fallbacks out of the mip path
            // entirely rather than relying on it to no-op.
            mipmaps: false,
            animation: None,
            video: None,
        }
    }

    /// The mean colour, in linear light; white for an empty image.
    pub fn mean(&self) -> [f32; 3] {
        let pixels = self.data.len() / 4;
        if pixels == 0 {
            return [1.0; 3];
        }
        let light: [f32; 256] = std::array::from_fn(|level| {
            let c = level as f32 / 255.0;
            match self.format {
                ImageFormat::Rgba8Unorm => c,
                ImageFormat::Rgba8UnormSrgb if c <= 0.04045 => c / 12.92,
                ImageFormat::Rgba8UnormSrgb => ((c + 0.055) / 1.055).powf(2.4),
            }
        });
        let count = pixels.min(MEAN_PIXELS);
        let mut sum = [0.0; 3];
        for i in 0..count as u64 {
            let at = (i.wrapping_mul(MEAN_STEP) % pixels as u64) as usize * 4;
            for (total, level) in sum.iter_mut().zip(self.data.iter().skip(at)) {
                *total += light[usize::from(*level)];
            }
        }
        sum.map(|total| total / count as f32)
    }

    /// Total byte count of the pixel buffer.
    pub fn byte_count(&self) -> usize {
        self.data.len()
    }
}

#[cfg(test)]
mod tests;
