//! kooch_render — renderers for kooch.

pub mod ao;
pub mod atmosphere;
pub mod camera_stack;
pub mod contact_shadow;
pub mod gi;
pub mod hi_z;
pub mod material;
pub mod mesh;
pub mod meshlet;
pub mod perf;
pub mod plugin;
pub mod post_process;
pub mod projection;
pub mod quality;
pub mod settings;
pub mod shadow;
pub mod sky;
pub mod texture;
pub mod ui;
pub mod vbuf64;
pub mod video;
pub mod view_camera;

/// Depth format shared by every renderer that writes into the editor's
/// offscreen viewport target. `Depth32Float` is universally supported
/// and gives enough precision without stencil (which we don't use).
pub const VIEWPORT_DEPTH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;

pub use camera_stack::{CameraStack, StackViews};
pub use contact_shadow::{ContactShadowSettings, ContactShadowUbo, contact_shadow_shader};
pub use hi_z::HiZ;
pub use material::{MaterialParams, MaterialPool};
pub use mesh::{Aabb, MeshVertex};
pub use meshlet::{
    MeshletBuildError, MeshletDescriptor, MeshletMesh, build_default_meshlets,
    build_meshlets_from_mesh,
};
pub use perf::EngineVramTracker;
pub use plugin::{RenderCorePlugin, RenderPlugin};
pub use projection::perspective_rh_reverse_z;
pub use sky::{ActiveSky, DEFAULT_SKY_SHADER, SkyPreview, SkyRenderPass, SkyTarget};
pub use texture::{GpuTexture, Image, ImageFormat, ImageLoader};
pub use vbuf64::{
    CLUSTER_ID_BITS, MAX_CLUSTER_ID, TRI_ID_BITS, TRI_ID_MASK, Vbuf64Support, pack_visibility,
    unpack_visibility,
};

pub use view_camera::ViewCamera;
