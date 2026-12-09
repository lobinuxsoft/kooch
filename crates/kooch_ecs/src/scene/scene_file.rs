//! A `.scene` file as an asset (#1920): what a component names, by Guid, to load a scene. The
//! asset database then resolves it the same in the editor, `cargo run` and a packaged build.

use kooch_core::asset_loader::{AssetLoader, AssetServer, LoadContext};
use kooch_core::prelude::{AssetError, AssetResult};

use super::document::SceneDocument;

/// A scene file. Its own type, so a scene picker lists scenes and not prefabs.
#[derive(Debug, Clone)]
pub struct SceneFile(pub SceneDocument);

/// Reads a `.scene` file into a [`SceneFile`].
pub struct SceneFileLoader;

impl AssetLoader<SceneFile> for SceneFileLoader {
    fn extensions(&self) -> &[&'static str] {
        &[kooch_core::scene_paths::SCENE_EXTENSION]
    }

    fn load(&self, bytes: &[u8], _ctx: &mut LoadContext<'_>) -> AssetResult<SceneFile> {
        let text = std::str::from_utf8(bytes).map_err(|e| AssetError::Loader(Box::new(e)))?;
        SceneDocument::parse(text)
            .map(SceneFile)
            .map_err(|e| AssetError::Loader(Box::new(e)))
    }
}

/// Registers [`SceneFileLoader`] on `server`, so every `.scene` gets an identity.
pub fn register_loader(server: &mut AssetServer) {
    server.register_loader::<SceneFile, _>(SceneFileLoader);
}
