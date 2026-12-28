//! `TextureArray` — an ordered list of textures a surface samples by layer, behind one binding
//! (#2047).

use kooch_core::Guid;
use kooch_core::asset_loader::{AssetError, AssetLoader, AssetResult, LoadContext};
use kooch_ecs::Reflect;
use serde::{Deserialize, Serialize};

use super::Image;

/// What a texture array file is called.
pub const TEXTURE_ARRAY_EXTENSION: &str = "texturearray";

/// Static type name its asset entries carry.
pub const TEXTURE_ARRAY_TYPE_NAME: &str = "kooch_render::texture::array::TextureArray";

/// Layers a surface picks by index.
#[derive(Clone, Debug, Default, PartialEq, Reflect, Serialize, Deserialize)]
#[reflect(category = "Rendering")]
pub struct TextureArray {
    /// Layer 0 first. The first one assigned sets the size and the others are scaled to it; an empty
    /// one is white.
    #[serde(default)]
    #[reflect(asset = "kooch_render::texture::asset::Image")]
    pub layers: Vec<Option<Guid>>,
}

/// Reads `*.texturearray`.
#[derive(Debug, Default, Clone, Copy)]
pub struct TextureArrayLoader;

impl AssetLoader<TextureArray> for TextureArrayLoader {
    fn extensions(&self) -> &[&'static str] {
        &[TEXTURE_ARRAY_EXTENSION]
    }

    fn load(&self, bytes: &[u8], _ctx: &mut LoadContext<'_>) -> AssetResult<TextureArray> {
        let text = std::str::from_utf8(bytes).map_err(|e| AssetError::Loader(Box::new(e)))?;
        ron::from_str(text).map_err(|e| AssetError::Loader(Box::new(e)))
    }
}

kooch_ecs::register_reflected_asset!(TextureArray, TextureArrayLoader);

/// `image`'s pixels at `width` by `height`, scaled when it is another size.
pub(crate) fn layer_pixels(image: &Image, width: u32, height: u32) -> Option<Vec<u8>> {
    if (image.width, image.height) == (width, height) {
        return Some(image.data.clone());
    }
    let source = image::RgbaImage::from_raw(image.width, image.height, image.data.clone())?;
    let filter = image::imageops::FilterType::Triangle;
    Some(image::imageops::resize(&source, width, height, filter).into_raw())
}
