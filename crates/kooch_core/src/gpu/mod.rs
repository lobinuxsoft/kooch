//! GPU context initialization via wgpu.
//!
//! [`GpuContext`] is the central GPU infrastructure for the engine,
//! holding the wgpu Instance, Adapter, Device, Queue, and Surface.
//!
//! # Example
//! ```ignore
//! // GpuContext is created automatically by WindowPlugin during resumed().
//! // Access it as a resource in any system:
//! fn my_system(resources: &mut Resources) {
//!     if let Some(gpu) = resources.get::<GpuContext>() {
//!         tracing::info!("Using GPU: {:?}", gpu.adapter_info());
//!     }
//! }
//! ```

mod context;
pub mod count;
pub mod dlss;
mod error;
mod features;
mod kept;
pub mod limits;
mod profiler;
pub mod sizing;
pub mod targets;
#[cfg(any(test, feature = "test-adapter"))]
mod test_adapter;
pub mod vram;

#[cfg(test)]
mod tests;

pub use context::{GpuContext, vsync_override};
pub use dlss::{DlssRuntime, DlssSdk, DlssSupport};
pub use error::GpuError;
pub use features::{all_required_features, engine_features, vbuf64_features};
pub use kept::KeptGroups;
pub use limits::{MAX_WORKGROUPS_PER_DIM, elevated_compute_limits, tiled_workgroups};
pub use profiler::{GpuQuery, GpuScopes};
pub use sizing::{buffer_bytes, grown, resized, texture_bytes};
pub use targets::{TargetDesc, TargetId, TargetPool};
#[cfg(any(test, feature = "test-adapter"))]
pub use test_adapter::test_adapter;
