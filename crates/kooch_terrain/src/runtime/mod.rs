//! The terrain's LOD runtime on the GPU (#2076): selection, generation, meshing and commit run as
//! a fixed list of dispatches the GPU opens and closes itself; the CPU uploads tables and records.

mod shaders;
