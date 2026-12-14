//! Global mesh pool — concatenated meshlet/vertex/triangle storage shared by every registered
//! `MeshletMesh`.

mod descriptor;
mod gpu;
mod gpu_owned;
mod pool;
mod region;
mod relocate;
mod slots;
mod terrain;
#[cfg(test)]
mod tests;
mod triangles;

pub use descriptor::{MeshDescriptor, MeshHandle};
pub use gpu::GpuGlobalMeshPool;
pub use gpu_owned::GpuMeshSizes;
pub use pool::{GlobalMeshPool, MeshBounds};
pub use region::RegionSize;
pub use slots::{Holes, Span};
pub use terrain::{TerrainField, TerrainPayload};
