//! A material's values for its shader's parameters (#1158), and how they pack for the GPU.

use std::collections::BTreeMap;

use kooch_core::Guid;
use serde::{Deserialize, Serialize};

use super::Material;
use super::shader::{MAX_PARAM_SCALARS, ParamKind, Shader, ShaderParam, TextureDefault};

/// One parameter's value, stored by name so a shader edit that reorders its params loses nothing.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum ParamValue {
    /// Any numeric kind; components past its width are ignored.
    Number([f32; 4]),
    /// A texture or an array of them: the asset, whichever its shader declares.
    Texture(Option<Guid>),
}

/// A material's values by parameter name.
pub type ParamValues = BTreeMap<String, ParamValue>;

/// A texture a slot binds, and what it samples when none is assigned.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct TextureRef {
    pub guid: Option<Guid>,
    pub fallback: TextureDefault,
    /// The view its shader declares: one texture, or an array.
    pub shape: wgpu::TextureViewDimension,
}

impl TextureRef {
    /// Each texture `params` declare, with none assigned.
    pub fn unassigned(params: &[ShaderParam]) -> impl Iterator<Item = Self> + '_ {
        params.iter().filter_map(|param| {
            Some(Self {
                guid: None,
                fallback: param.texture,
                shape: param.kind.shape()?,
            })
        })
    }
}

/// What one material slot uploads.
#[derive(Clone, Debug, PartialEq)]
pub struct PackedParams {
    pub values: [f32; MAX_PARAM_SCALARS as usize],
    /// In group-4 order, as many as the shader declares.
    pub textures: Vec<TextureRef>,
}

impl PackedParams {
    /// The engine's PBR surface: its three maps in their slots and no shader values.
    pub fn default_surface(material: &Material) -> Self {
        let maps = [material.albedo, material.normal, material.metal_roughness];
        Self {
            values: [0.0; MAX_PARAM_SCALARS as usize],
            textures: TextureRef::unassigned(&Shader::default_surface().params)
                .zip(maps)
                .map(|(texture, guid)| TextureRef { guid, ..texture })
                .collect(),
        }
    }

    /// A custom shader: each declared parameter at its offset, the material's value or the default.
    pub fn for_shader(material: &Material, params: &[ShaderParam]) -> Self {
        let mut packed = Self {
            values: [0.0; MAX_PARAM_SCALARS as usize],
            textures: Vec::new(),
        };
        for param in params {
            let value = material.values.get(&param.name);
            if let Some(shape) = param.kind.shape() {
                let guid = match value {
                    Some(ParamValue::Texture(guid)) => *guid,
                    _ => None,
                };
                packed.textures.push(TextureRef {
                    guid,
                    fallback: param.texture,
                    shape,
                });
                continue;
            }
            let number = match value {
                Some(ParamValue::Number(n)) => *n,
                _ => param.default,
            };
            let width = param.kind.width() as usize;
            let at = param.offset as usize;
            packed.values[at..at + width].copy_from_slice(&number[..width]);
        }
        packed
    }
}

/// Drops the values `params` does not declare with the same kind — what switching shader keeps.
pub fn retain_declared(values: &mut ParamValues, params: &[ShaderParam]) {
    values.retain(|name, value| {
        params.iter().any(|p| {
            p.name == *name
                && matches!(
                    (p.kind, *value),
                    (
                        ParamKind::Texture | ParamKind::TextureArray,
                        ParamValue::Texture(_)
                    ) | (
                        ParamKind::Float
                            | ParamKind::Int
                            | ParamKind::Vec2
                            | ParamKind::Vec3
                            | ParamKind::Vec4
                            | ParamKind::Color,
                        ParamValue::Number(_)
                    )
                )
        })
    });
}

#[cfg(test)]
mod tests;
