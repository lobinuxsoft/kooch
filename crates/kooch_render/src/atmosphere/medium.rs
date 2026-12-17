//! What an atmosphere is made of: absorption and scattering per altitude, and how each term
//! scatters light. Ported from Bevy (`bevy_light::atmosphere::ScatteringMedium` and
//! `bevy_pbr::medium`, bevy d27c313, MIT OR Apache-2.0); curve and texture phases left out.

use glam::{Vec3, Vec4};

/// Bevy's Earth: the 100 km shell its medium is normalised to.
pub const EARTH_ATMOSPHERE_HEIGHT: f32 = 100_000.0;

/// Earth's Rayleigh scattering per metre; air scatters blue most.
const EARTH_RAYLEIGH: Vec3 = Vec3::new(5.802e-6, 13.558e-6, 33.100e-6);

/// The sky colour that reproduces Earth's air in [`ScatteringMedium::with_sky`].
pub const EARTH_SKY: Vec3 = Vec3::new(5.802 / 33.1, 13.558 / 33.1, 1.0);

/// Bevy's `PHASE_MAPPING_N`: the phase LUT spends its rows near forward and back scattering.
const PHASE_MAPPING_N: f32 = 0.5;

/// How a term's density falls with altitude; `p` is 0 at the top of the shell and 1 at the ground.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Falloff {
    Linear,
    Exponential { scale: f32 },
    Tent { center: f32, width: f32 },
}

impl Falloff {
    pub fn sample(&self, p: f32) -> f32 {
        match *self {
            Falloff::Linear => p,
            Falloff::Exponential { scale } => {
                if scale == 0.0 {
                    p
                } else {
                    let s = -1.0 / scale;
                    let exp_p_s = ((1.0 - p) * s).exp();
                    let exp_s = s.exp();
                    (exp_p_s - exp_s) / (1.0 - exp_s)
                }
            }
            Falloff::Tent { center, width } => (1.0 - (p - center).abs() / (0.5 * width)).max(0.0),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PhaseFunction {
    Isotropic,
    Rayleigh,
    Mie { asymmetry: f32 },
}

impl PhaseFunction {
    pub fn sample(&self, neg_l_dot_v: f32) -> f32 {
        const FRAC_4_PI: f32 = 0.25 / std::f32::consts::PI;
        const FRAC_3_16_PI: f32 = 0.1875 / std::f32::consts::PI;
        match *self {
            PhaseFunction::Isotropic => FRAC_4_PI,
            PhaseFunction::Rayleigh => FRAC_3_16_PI * (1.0 + neg_l_dot_v * neg_l_dot_v),
            PhaseFunction::Mie { asymmetry } => {
                let g2 = asymmetry * asymmetry;
                let denom = 1.0 + g2 - 2.0 * asymmetry * neg_l_dot_v;
                FRAC_4_PI * (1.0 - g2) / (denom * denom.sqrt())
            }
        }
    }
}

/// One constituent: coefficients per metre at full density.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ScatteringTerm {
    pub absorption: Vec3,
    pub scattering: Vec3,
    pub falloff: Falloff,
    pub phase: PhaseFunction,
}

/// Bevy's aerosol model: an optical depth turned into a Mie term.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Aerosol {
    pub optical_depth: f32,
    pub angstrom_exponent: f32,
    pub single_scattering_albedo: f32,
    pub asymmetry: f32,
    pub scale_height: f32,
}

impl Default for Aerosol {
    fn default() -> Self {
        Self {
            optical_depth: 0.005328,
            angstrom_exponent: 0.0,
            single_scattering_albedo: 0.9,
            asymmetry: 0.8,
            scale_height: 1_200.0,
        }
    }
}

impl Aerosol {
    pub fn scattering_term(&self, atmosphere_height: f32) -> ScatteringTerm {
        const RGB_WAVELENGTHS: Vec3 = Vec3::new(680.0, 550.0, 440.0);
        const REFERENCE_WAVELENGTH: f32 = 550.0;
        let scale = self.scale_height / atmosphere_height;
        let falloff_integral = atmosphere_height * (scale - 1.0 / (1.0 / scale).exp_m1());
        let wavelength_scale =
            (RGB_WAVELENGTHS / REFERENCE_WAVELENGTH).map(|x| x.powf(-self.angstrom_exponent));
        let extinction = wavelength_scale * (self.optical_depth / falloff_integral);
        ScatteringTerm {
            absorption: extinction * (1.0 - self.single_scattering_albedo),
            scattering: extinction * self.single_scattering_albedo,
            falloff: Falloff::Exponential { scale },
            phase: PhaseFunction::Mie {
                asymmetry: self.asymmetry,
            },
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct ScatteringMedium {
    pub falloff_resolution: u32,
    pub phase_resolution: u32,
    pub terms: Vec<ScatteringTerm>,
}

impl Default for ScatteringMedium {
    fn default() -> Self {
        Self::earth(256, 256)
    }
}

impl ScatteringMedium {
    pub fn earth(falloff_resolution: u32, phase_resolution: u32) -> Self {
        Self::earth_with_aerosol(falloff_resolution, phase_resolution, Aerosol::default())
    }

    pub fn earth_with_aerosol(
        falloff_resolution: u32,
        phase_resolution: u32,
        aerosol: Aerosol,
    ) -> Self {
        const RAYLEIGH_SCALE_HEIGHT: f32 = 8_000.0;
        const OZONE_PEAK_ALTITUDE: f32 = 25_000.0;
        const OZONE_LAYER_WIDTH: f32 = 30_000.0;
        Self {
            falloff_resolution,
            phase_resolution,
            terms: vec![
                ScatteringTerm {
                    absorption: Vec3::ZERO,
                    scattering: EARTH_RAYLEIGH,
                    falloff: Falloff::Exponential {
                        scale: RAYLEIGH_SCALE_HEIGHT / EARTH_ATMOSPHERE_HEIGHT,
                    },
                    phase: PhaseFunction::Rayleigh,
                },
                aerosol.scattering_term(EARTH_ATMOSPHERE_HEIGHT),
                ScatteringTerm {
                    absorption: Vec3::new(0.650e-6, 1.881e-6, 0.085e-6),
                    scattering: Vec3::ZERO,
                    falloff: Falloff::Tent {
                        center: 1.0 - OZONE_PEAK_ALTITUDE / EARTH_ATMOSPHERE_HEIGHT,
                        width: OZONE_LAYER_WIDTH / EARTH_ATMOSPHERE_HEIGHT,
                    },
                    phase: PhaseFunction::Isotropic,
                },
            ],
        }
    }

    /// Bevy's Earth with its Rayleigh scattering recoloured: `sky` is that term's colour, Earth's
    /// being [`EARTH_SKY`], with blue kept at Earth's strength.
    pub fn with_sky(sky: Vec3) -> Self {
        let mut medium = Self::default();
        if let Some(rayleigh) = medium.terms.first_mut() {
            rayleigh.scattering = sky.max(Vec3::ZERO) * EARTH_RAYLEIGH.z;
        }
        medium
    }

    /// Bevy's `prepare_asset`: absorption then scattering per altitude, `falloff_resolution × 2`.
    pub fn density_texels(&self) -> Vec<Vec4> {
        let n = self.falloff_resolution.max(1);
        let row = |coefficient: fn(&ScatteringTerm) -> Vec3| {
            (0..n).map(move |i| {
                let falloff = (i as f32 + 0.5) / n as f32;
                self.terms
                    .iter()
                    .map(|term| coefficient(term).extend(0.0) * term.falloff.sample(falloff))
                    .sum::<Vec4>()
            })
        };
        row(|t| t.absorption).chain(row(|t| t.scattering)).collect()
    }

    /// Scattering × phase per altitude and angle, `falloff_resolution × phase_resolution`.
    pub fn scattering_texels(&self) -> Vec<Vec4> {
        let (n, m) = (self.falloff_resolution.max(1), self.phase_resolution.max(1));
        let inv_n = 1.0 / PHASE_MAPPING_N;
        (0..n * m)
            .map(|raw_i| {
                let (i, j) = (raw_i % n, raw_i / n);
                let falloff = (i as f32 + 0.5) / n as f32;
                let phase = (j as f32 + 0.5) / m as f32;
                let s = 2.0 * phase - 1.0;
                let neg_l_dot_v = s.signum() * (1.0 - (1.0 - s.abs()).powf(inv_n));
                self.terms
                    .iter()
                    .map(|term| {
                        let f = term.falloff.sample(falloff);
                        (term.scattering * term.phase.sample(neg_l_dot_v) * f).extend(0.0)
                    })
                    .sum::<Vec4>()
            })
            .collect()
    }
}
