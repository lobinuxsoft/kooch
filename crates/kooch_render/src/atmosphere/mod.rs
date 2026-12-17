//! Bevy's atmosphere (Hillaire 2020), ported for INTI's sky layer (#248, epic #2176): a scattering
//! medium per planet, and LUTs that turn the sky into one texture read per pixel. The aerial-view
//! LUT is the camera froxel volume the fog of #977 shares.

mod luts;
mod medium;
mod uniforms;

pub use luts::{AtmosphereFrame, AtmosphereLuts};
pub use medium::{
    Aerosol, EARTH_ATMOSPHERE_HEIGHT, Falloff, PhaseFunction, ScatteringMedium, ScatteringTerm,
};
pub use uniforms::{
    AtmosphereSettings, AtmosphereUniform, LightUniform, LightsUniform, MAX_LIGHTS,
    SUN_ANGULAR_SIZE, TransformsUniform, ViewUniform, atmosphere_transforms,
};

#[cfg(test)]
mod tests;
