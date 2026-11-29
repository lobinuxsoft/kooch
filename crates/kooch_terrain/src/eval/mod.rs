//! The generator on the CPU (#313 step 3b): naga's IR of a `planet` shader, walked over intervals.
//!
//! [`Generator::range`] bounds the SDF over a box, so `choose_lods` can give no slot to a block the
//! generator proves all rock or all air (Zylann's range analysis). [`Generator::sample`] is the
//! same walk at one point, rounded as the GPU rounds, for the collision of step 6. Any construct
//! it cannot bound makes the answer unknown, never wrong.

mod math;
mod num;
mod ops;
mod run;
mod shell;
#[cfg(test)]
mod tests;
mod value;
mod volume;

use glam::DVec3;
use naga::{Expression as E, Function, Handle, Module};

use crate::PLANET_INPUT_WGSL;
use crate::lod::{Base, Shape};
use num::{Mode, Num, to_f32};
use run::Machine;
use value::{Kind, Lanes, Value, zero};

/// Why an evaluation gave up; every one of them leaves the block a candidate.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Fault {
    Unsupported(&'static str),
    /// A branch or loop whose way depends on where in the box the sample is.
    Unbounded,
    Budget,
}

/// A planet's generator, parsed once and evaluated on the CPU.
pub struct Generator {
    module: Module,
    planet: Handle<Function>,
    /// `fn planet_material`, when the generator paints (#1951).
    paint: Option<Handle<Function>>,
    /// `fn volume_<i>` in order, the volumes joined in (#1957).
    volumes: Vec<Handle<Function>>,
    constants: Vec<Option<Value>>,
}

impl Generator {
    /// `generator` as a `planet` shader holds it: the fragment that defines `fn planet`.
    pub fn parse(generator: &str) -> Result<Self, String> {
        let source = format!("{PLANET_INPUT_WGSL}{generator}");
        let module =
            naga::front::wgsl::parse_str(&source).map_err(|e| e.emit_to_string(&source))?;
        naga::valid::Validator::new(
            naga::valid::ValidationFlags::all(),
            naga::valid::Capabilities::all(),
        )
        .validate(&module)
        .map_err(|e| e.emit_to_string(&source))?;
        let named = |name: &str| {
            module
                .functions
                .iter()
                .find(|(_, f)| f.name.as_deref() == Some(name))
                .map(|(h, _)| h)
        };
        let planet = named("planet").ok_or("the generator has no `fn planet`")?;
        let paint = named("planet_material");
        let volumes = (0..).map_while(|i| named(&format!("volume_{i}"))).collect();
        let constants = constants(&module);
        Ok(Self {
            module,
            planet,
            paint,
            volumes,
            constants,
        })
    }

    /// The SDF anywhere in the box from `min` to `max` (planet space, metres), or `None` when
    /// the generator cannot be bounded there.
    pub fn range(&self, shape: &Shape, min: DVec3, max: DVec3, planet: u32) -> Option<(f64, f64)> {
        let input = range_input(&self.module, shape, min, max, planet).ok()?;
        let out = self.run(input, Mode::Range).ok()?;
        (out.lo.is_finite() && out.hi.is_finite()).then_some((out.lo, out.hi))
    }

    /// The SDF at `point`, as the GPU computes it to f32 rounding.
    pub fn sample(&self, shape: &Shape, point: DVec3, planet: u32) -> Option<f32> {
        let value = point_input(shape, point, planet, 0.0).value(&self.module, Mode::Point);
        let out = self.run(value.ok()?, Mode::Point).ok()?;
        out.is_point().then_some(out.lo as f32)
    }

    /// What the ground at `point` is made of (#1951): its four heaviest layers and their share,
    /// strongest first, quantised as the material pass packs them. Like the GPU, it measures on the
    /// surface nearest `point`, with the slope over the finest voxel.
    pub fn material(&self, shape: &Shape, point: DVec3, planet: u32) -> Option<[(u8, f32); 4]> {
        let Some(paint) = self.paint else {
            return Some(strongest(&[1.0]));
        };
        let rise = |axis: DVec3| -> Option<f64> {
            let up = self.sample(shape, point + axis * shape.voxel, planet)?;
            let down = self.sample(shape, point - axis * shape.voxel, planet)?;
            Some(f64::from(up - down))
        };
        let gradient = DVec3::new(rise(DVec3::X)?, rise(DVec3::Y)?, rise(DVec3::Z)?);
        let mut input = point_input(shape, point, planet, 0.0);
        if let Some(normal) = gradient.try_normalize() {
            let up = DVec3::from_array(input.direction.map(|n| n.lo));
            let distance = f64::from(self.sample(shape, point, planet)?);
            input = point_input(
                shape,
                point - normal * distance,
                planet,
                1.0 - normal.dot(up),
            );
        }
        let value = input.value(&self.module, Mode::Point).ok()?;
        let mut machine = Machine::new(&self.module, &self.constants, Mode::Point);
        let Value::Parts(parts) = machine.call(paint, vec![value]).ok()? else {
            return None;
        };
        let weights: Vec<f64> = parts
            .iter()
            .map(|part| part.num().map(|n| n.lo))
            .collect::<Result<_, _>>()
            .ok()?;
        Some(strongest(&weights))
    }

    fn run(&self, input: Value, mode: Mode) -> Result<Num, Fault> {
        let mut machine = Machine::new(&self.module, &self.constants, mode);
        machine.call(self.planet, vec![input])?.num()
    }
}

/// `strongest` in `generate.wgsl`: the four heaviest layers, strongest first, each share in 15ths
/// of their sum and the fourth what the others leave. None weighs: layer 0.
fn strongest(weights: &[f64]) -> [(u8, f32); 4] {
    let mut top = [(0u8, 0.0f64); 4];
    for (id, &w) in weights.iter().enumerate().take(32) {
        if let Some(at) = top.iter().position(|&(_, held)| w > held) {
            top.copy_within(at..3, at + 1);
            top[at] = (id as u8, w);
        }
    }
    let sum: f64 = top.iter().map(|&(_, w)| w).sum();
    if !(sum > 0.0) {
        return [(0, 1.0), (0, 0.0), (0, 0.0), (0, 0.0)];
    }
    let mut left = 15.0;
    let mut out = [(0u8, 0.0f32); 4];
    for (slot, &(id, w)) in top.iter().enumerate() {
        let share = if slot < 3 {
            (w / sum * 15.0).round()
        } else {
            f64::max(left, 0.0)
        };
        left -= share;
        out[slot] = (id, (share / 15.0) as f32);
    }
    out
}

/// `PlanetInput` at one point, as the generate pass builds it.
fn point_input(shape: &Shape, point: DVec3, planet: u32, slope: f64) -> PlanetValue {
    let distance = point.length();
    let (altitude, up) = match shape.base {
        Base::Sphere => (distance - shape.radius, point / distance.max(1e-6)),
        Base::Plane => (point.y, DVec3::Y),
    };
    PlanetValue {
        position: point.to_array().map(Num::point),
        altitude: Num::point(altitude),
        direction: up.to_array().map(Num::point),
        radius: shape.radius,
        planet,
        slope,
    }
}

/// Whether a block whose samples the generator bounds by `range` can hold surface. The GPU stores
/// `sdf / voxel` in f16, so a value within a hair of zero may land on either side.
pub(crate) fn may_cross(range: Option<(f64, f64)>, voxel: f64) -> bool {
    let margin = voxel * 1e-4;
    range.is_none_or(|(lo, hi)| lo <= margin && hi >= -margin)
}

/// `PlanetInput` as intervals, by member name.
struct PlanetValue {
    position: [Num; 3],
    altitude: Num,
    direction: [Num; 3],
    radius: f64,
    planet: u32,
    /// Only `planet_material` reads it; `planet` sees 0, as on the GPU.
    slope: f64,
}

impl PlanetValue {
    fn value(&self, module: &Module, mode: Mode) -> Result<Value, Fault> {
        let ty = module
            .types
            .iter()
            .find(|(_, t)| t.name.as_deref() == Some("PlanetInput"))
            .map(|(h, _)| h)
            .ok_or(Fault::Unsupported("no PlanetInput"))?;
        let naga::TypeInner::Struct { members, .. } = &module.types[ty].inner else {
            return Err(Fault::Unsupported("PlanetInput is not a struct"));
        };
        let vector = |n: [Num; 3], ulps| {
            let mut lanes = Lanes::splat(Kind::F32, 3, Num::ANY);
            for (lane, n) in lanes.n.iter_mut().zip(n) {
                *lane = to_f32(n, ulps, mode);
            }
            Value::Lanes(lanes)
        };
        let scalar = |kind, n| Value::Lanes(Lanes::scalar(kind, n));
        let parts = members
            .iter()
            .map(|member| match member.name.as_deref() {
                // The GPU adds the tile's f32 origin to an f32 offset: two roundings.
                Some("position") => Ok(vector(self.position, 2)),
                Some("direction") => Ok(vector(self.direction, 4)),
                Some("altitude") => Ok(scalar(Kind::F32, to_f32(self.altitude, 0, mode))),
                Some("radius") => Ok(scalar(Kind::F32, to_f32(Num::point(self.radius), 0, mode))),
                Some("planet") => Ok(scalar(Kind::U32, Num::point(f64::from(self.planet)))),
                Some("slope") => Ok(scalar(Kind::F32, to_f32(Num::point(self.slope), 0, mode))),
                _ => zero(module, member.ty),
            })
            .collect::<Result<_, _>>()?;
        Ok(Value::Parts(parts))
    }
}

/// Every sample of a box, as intervals: where it is, how high, which way is up.
fn range_input(
    module: &Module,
    shape: &Shape,
    min: DVec3,
    max: DVec3,
    planet: u32,
) -> Result<Value, Fault> {
    let position = [0, 1, 2].map(|i| Num::new(min[i], max[i]));
    if shape.base == Base::Plane {
        return PlanetValue {
            position,
            altitude: Num::new(min.y, max.y),
            direction: [0.0, 1.0, 0.0].map(Num::point),
            radius: shape.radius,
            planet,
            slope: 0.0,
        }
        .value(module, Mode::Range);
    }
    let (near, far) = crate::lod::radial(min, max);
    // The GPU's altitude is exact to a few f32 steps of the excess it starts from.
    let slack = 1e-5 * (near - shape.radius).abs().max((far - shape.radius).abs()) + 1e-3;
    let altitude = Num::new(near - shape.radius, far - shape.radius).pad(slack);
    let distance = Num::new(near.max(1e-6), far.max(1e-6));
    let direction = position.map(|p| {
        let n = p.div(distance);
        n.max(Num::point(-1.0)).min(Num::point(1.0))
    });
    PlanetValue {
        position,
        altitude,
        direction,
        radius: shape.radius,
        planet,
        slope: 0.0,
    }
    .value(module, Mode::Range)
}

/// The module's constants, which naga has already folded into literals and compositions.
fn constants(module: &Module) -> Vec<Option<Value>> {
    let mut out: Vec<Option<Value>> = Vec::with_capacity(module.constants.len());
    for (_, constant) in module.constants.iter() {
        let value = global(module, &out, constant.init).ok();
        out.push(value);
    }
    out
}

fn global(module: &Module, known: &[Option<Value>], h: Handle<E>) -> Result<Value, Fault> {
    match &module.global_expressions[h] {
        E::Literal(literal) => Ok(Value::Lanes(run::literal_lanes(*literal)?)),
        E::Constant(c) => known
            .get(c.index())
            .cloned()
            .flatten()
            .ok_or(Fault::Unsupported("a constant declared after its use")),
        E::ZeroValue(ty) => zero(module, *ty),
        E::Compose { ty, components } => {
            let parts = components
                .iter()
                .map(|&c| global(module, known, c))
                .collect::<Result<_, _>>()?;
            run::compose(module, *ty, parts)
        }
        E::Splat { size, value } => {
            let lane = global(module, known, *value)?.lanes()?;
            Ok(Value::Lanes(Lanes::splat(
                lane.kind,
                *size as u8,
                lane.n[0],
            )))
        }
        _ => Err(Fault::Unsupported("a constant naga did not fold")),
    }
}
