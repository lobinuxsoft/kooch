//! The terrain's LOD runtime on the GPU (#2076): selection, generation, meshing and commit run as
//! a fixed list of dispatches the GPU opens and closes itself; the CPU uploads tables and records.

#[cfg(test)]
mod audit;
mod budget;
mod buffers;
mod field_fill;
mod frame;
mod groups;
mod kit;
mod layout;
#[cfg(test)]
mod mirror;
pub(crate) mod passes;
mod payload;
mod record;
mod ring;
mod run;
mod shaders;
mod tables;

#[cfg(test)]
pub(crate) use audit::Audit;
pub(crate) use field_fill::FieldFill;
pub(crate) use frame::Inputs;
pub(crate) use kit::Code;
#[cfg(test)]
pub(crate) use kit::Kit;
pub(crate) use run::Runtime;
