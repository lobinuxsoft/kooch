//! The stamp stack (#1954): shapes a terrain lists, applied in order over its generator.
//!
//! Instances are data, never code: the generate pass walks one buffer of them after `fn planet`,
//! and the CPU twin applies the same stack here, so moving a stamp recompiles nothing and only the
//! blocks inside its old and new bounds generate again. Godot Voxel's `VoxelModifier` is the model.

mod buffer;
#[cfg(test)]
mod tests;

use bytemuck::{Pod, Zeroable};
use glam::{DMat3, DVec3, Vec3};
use kooch_core::Guid;
use kooch_ecs::Reflect;
use kooch_ecs::reflect::{FieldChoice, FieldCondition, FieldRange};

use std::sync::Arc;

use crate::eval::Generator;
use crate::field::Field;
use crate::lod::{Base, Shape};

pub use buffer::StampBuffer;

pub const SHAPE_SPHERE: u32 = 0;
pub const SHAPE_BOX: u32 = 1;
/// Upright, `height` from cap to cap.
pub const SHAPE_CAPSULE: u32 = 2;
/// Lying along the ground: `radius` to the tube's centre, `tube` its thickness.
pub const SHAPE_TORUS: u32 = 3;
/// Base `radius` below, apex `height` above it, centred between the two.
pub const SHAPE_CONE: u32 = 4;
/// A `volume` shader's shape (#1957), kept inside `radius`.
pub const SHAPE_VOLUME: u32 = 5;
/// A `.kfield` (#709) stretched over the box `size`: a heightmap, or a distance baked from a mesh.
pub const SHAPE_FIELD: u32 = 6;

pub const OPERATION_ADD: u32 = 0;
pub const OPERATION_SUBTRACT: u32 = 1;
pub const OPERATION_INTERSECT: u32 = 2;

/// One entry of [`Terrain::stamps`](crate::Terrain::stamps), placed on the ground's tangent frame:
/// its up is away from a sphere's centre, or +Y on a plane.
#[derive(Debug, Clone, PartialEq, Reflect)]
pub struct Stamp {
    /// Off leaves the ground as the stamps before it made it.
    pub enabled: bool,
    #[reflect(choices = SHAPE_CHOICES)]
    pub shape: u32,
    /// Add raises rock, subtract digs, intersect keeps only what is inside the shape.
    #[reflect(choices = OPERATION_CHOICES)]
    pub operation: u32,
    /// The shape's centre in the terrain's space, in metres.
    pub position: Vec3,
    /// Degrees the shape turns about the ground's up at `position`.
    #[reflect(range = TURN_RANGE)]
    pub turn: f32,
    #[reflect(range = LENGTH_RANGE, shown_when = IS_ROUND)]
    pub radius: f32,
    /// Half the box's side on each axis: x and z along the ground, y up.
    #[reflect(shown_when = IS_BOX)]
    pub size: Vec3,
    /// The full height of a capsule or a cone, along the ground's up.
    #[reflect(range = LENGTH_RANGE, shown_when = IS_TALL)]
    pub height: f32,
    /// A torus' tube radius.
    #[reflect(range = LENGTH_RANGE, shown_when = IS_TORUS)]
    pub tube: f32,
    /// The `volume` shader whose shape it stamps, in the stamp's space with `y` up.
    #[reflect(
        asset = "kooch_render::material::shader::Shader",
        shown_when = IS_VOLUME
    )]
    pub volume: Option<Guid>,
    /// The `.kfield` whose shape it stamps over its `size`.
    #[reflect(asset = "kooch_terrain::field::Field", shown_when = IS_FIELD)]
    pub field: Option<Guid>,
    /// Metres over which the shape melts into the ground; 0 is a sharp edge.
    #[reflect(range = LENGTH_RANGE)]
    pub smooth: f32,
    /// How much of the stamp shows: 0 is the ground without it, 1 all of it.
    #[reflect(range = UNIT_RANGE)]
    pub opacity: f32,
    /// The material layer (#1951) its surface is painted with.
    #[reflect(range = LAYER_RANGE)]
    pub layer: u32,
    /// How strongly `layer` covers its surface: 0 leaves the generator's layers.
    #[reflect(range = UNIT_RANGE)]
    pub paint: f32,
}

impl Default for Stamp {
    fn default() -> Self {
        Self {
            enabled: true,
            shape: SHAPE_SPHERE,
            operation: OPERATION_ADD,
            position: Vec3::ZERO,
            turn: 0.0,
            radius: 5.0,
            size: Vec3::splat(5.0),
            height: 10.0,
            tube: 1.5,
            volume: None,
            field: None,
            smooth: 1.0,
            opacity: 1.0,
            layer: 1,
            paint: 0.0,
        }
    }
}

pub static SHAPE_CHOICES: &[FieldChoice] = &[
    FieldChoice {
        label: "Sphere",
        value: SHAPE_SPHERE as i64,
    },
    FieldChoice {
        label: "Box",
        value: SHAPE_BOX as i64,
    },
    FieldChoice {
        label: "Capsule",
        value: SHAPE_CAPSULE as i64,
    },
    FieldChoice {
        label: "Torus",
        value: SHAPE_TORUS as i64,
    },
    FieldChoice {
        label: "Cone",
        value: SHAPE_CONE as i64,
    },
    FieldChoice {
        label: "Volume",
        value: SHAPE_VOLUME as i64,
    },
    FieldChoice {
        label: "Field",
        value: SHAPE_FIELD as i64,
    },
];

pub static OPERATION_CHOICES: &[FieldChoice] = &[
    FieldChoice {
        label: "Add",
        value: OPERATION_ADD as i64,
    },
    FieldChoice {
        label: "Subtract",
        value: OPERATION_SUBTRACT as i64,
    },
    FieldChoice {
        label: "Intersect",
        value: OPERATION_INTERSECT as i64,
    },
];

static IS_ROUND: FieldCondition = FieldCondition {
    field: "shape",
    values: &[
        SHAPE_SPHERE as i64,
        SHAPE_CAPSULE as i64,
        SHAPE_TORUS as i64,
        SHAPE_CONE as i64,
        SHAPE_VOLUME as i64,
    ],
};

static IS_FIELD: FieldCondition = FieldCondition {
    field: "shape",
    values: &[SHAPE_FIELD as i64],
};

static IS_VOLUME: FieldCondition = FieldCondition {
    field: "shape",
    values: &[SHAPE_VOLUME as i64],
};

static IS_TALL: FieldCondition = FieldCondition {
    field: "shape",
    values: &[SHAPE_CAPSULE as i64, SHAPE_CONE as i64],
};

static IS_TORUS: FieldCondition = FieldCondition {
    field: "shape",
    values: &[SHAPE_TORUS as i64],
};

static IS_BOX: FieldCondition = FieldCondition {
    field: "shape",
    values: &[SHAPE_BOX as i64, SHAPE_FIELD as i64],
};

const TURN_RANGE: FieldRange = FieldRange {
    min: -180.0,
    max: 180.0,
    step: 1.0,
};

const LENGTH_RANGE: FieldRange = FieldRange {
    min: 0.0,
    max: 1.0e6,
    step: 0.1,
};

const UNIT_RANGE: FieldRange = FieldRange {
    min: 0.0,
    max: 1.0,
    step: 0.01,
};

const LAYER_RANGE: FieldRange = FieldRange {
    min: 0.0,
    max: (crate::LAYERS - 1) as f64,
    step: 1.0,
};

/// A stamp in the generate pass. Mirrors `Stamp` in `generate.wgsl`; 112 bytes.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable, Debug, PartialEq)]
pub struct GpuStamp {
    /// The centre in finest voxels, rounded down: a sample's offset from it is an exact integer
    /// before any float, so a stamp is as sharp at Earth radius as at the origin.
    pub centre: [i32; 3],
    pub shape: u32,
    /// What `centre` dropped, in metres.
    pub rest: [f32; 3],
    pub operation: u32,
    /// Rows of the turn from the terrain's space into the stamp's.
    pub x: [f32; 3],
    pub smooth: f32,
    pub y: [f32; 3],
    pub opacity: f32,
    pub z: [f32; 3],
    pub layer: u32,
    /// Half extents of a box; else the radius in `x` and, by shape, the capsule's half segment,
    /// the torus' tube or the cone's half height in `y`.
    pub size: [f32; 3],
    pub paint: f32,
    /// The terrain's field a field stamp samples, or the volume a volume stamp evaluates; and a
    /// field's gain from `Field::gain`.
    pub field: u32,
    pub gain: f32,
    pub pad: [u32; 2],
}

/// One enabled stamp, measured for the CPU.
#[derive(Clone, Debug)]
struct Placed {
    /// A field stamp's texels, its index among the terrain's fields, and its gain.
    field: Option<(Arc<Field>, u32, f64)>,
    /// A volume stamp's index among the joined volumes.
    volume: u32,
    centre: DVec3,
    /// Rows: the terrain's space into the stamp's.
    turn: DMat3,
    shape: u32,
    operation: u32,
    size: DVec3,
    smooth: f64,
    opacity: f64,
}

/// A terrain's stamps as both sides evaluate them.
#[derive(Clone, Debug, Default)]
pub struct Stack {
    /// What it was built from, to tell what an edit changed.
    pub(crate) stamps: Vec<Stamp>,
    /// The volumes joined into the generator, in index order; a volume stamp naming none is off.
    pub(crate) volumes: Vec<Guid>,
    /// The fields its stamps name, in index order; a field stamp naming none is off.
    pub(crate) fields: Vec<(Guid, Arc<Field>)>,
    placed: Vec<Placed>,
    pub(crate) gpu: std::sync::Arc<[GpuStamp]>,
    /// Bumped on every change, so a collider built before it is rebuilt.
    pub(crate) revision: u32,
}

impl Stack {
    /// `stamps` on a ground of `base` whose finest voxel is `fine` metres, with `volumes` joined.
    pub(crate) fn new(
        stamps: &[Stamp],
        (volumes, fields): Named<'_>,
        base: Base,
        fine: f64,
        revision: u32,
    ) -> Self {
        let live: Vec<(&Stamp, Placed)> = stamps
            .iter()
            .filter(|stamp| stamp.enabled && stamp.opacity > 0.0)
            .filter_map(|stamp| {
                let mut placed = place(stamp, base);
                if stamp.shape == SHAPE_VOLUME {
                    let index = volumes.iter().position(|v| Some(*v) == stamp.volume)?;
                    placed.volume = u32::try_from(index).ok()?;
                }
                if stamp.shape == SHAPE_FIELD {
                    let index = fields.iter().position(|(g, _)| Some(*g) == stamp.field)?;
                    let field = Arc::clone(&fields.get(index)?.1);
                    let gain = field.gain(placed.size);
                    placed.field = Some((field, index as u32, gain));
                }
                Some((stamp, placed))
            })
            .collect();
        let gpu = live
            .iter()
            .map(|(stamp, placed)| record(stamp, placed, fine))
            .collect();
        Self {
            stamps: stamps.to_vec(),
            volumes: volumes.to_vec(),
            fields: fields.to_vec(),
            placed: live.into_iter().map(|(_, placed)| placed).collect(),
            gpu,
            revision,
        }
    }

    /// `d`, the generator's SDF at `point`, with every stamp applied. `joined` evaluates volumes.
    pub(crate) fn apply(&self, point: DVec3, d: f64, joined: Joined<'_>) -> f64 {
        self.placed.iter().fold(d, |d, stamp| {
            let s = distance(stamp, stamp.turn * (point - stamp.centre), joined);
            let k = stamp.smooth;
            let applied = match stamp.operation {
                OPERATION_SUBTRACT => smooth_max(d, -s, k),
                OPERATION_INTERSECT => smooth_max(d, s, k),
                _ => smooth_min(d, s, k),
            };
            d + (applied - d) * stamp.opacity
        })
    }

    /// `(lo, hi)`, the generator's range over the box, with every stamp applied: each shape is
    /// bounded from the box's centre, an SDF changing by at most its distance.
    pub(crate) fn bound(
        &self,
        (min, max): (DVec3, DVec3),
        range: (f64, f64),
        joined: Joined<'_>,
    ) -> (f64, f64) {
        let centre = (min + max) * 0.5;
        let reach = (max - min).length() * 0.5;
        self.placed.iter().fold(range, |(lo, hi), stamp| {
            let (slo, shi) =
                shape_range(stamp, stamp.turn * (centre - stamp.centre), reach, joined);
            // A smooth blend moves the hard result by at most a quarter of its radius.
            let k = stamp.smooth * 0.25;
            let (alo, ahi) = match stamp.operation {
                OPERATION_SUBTRACT => (lo.max(-shi), hi.max(-slo) + k),
                OPERATION_INTERSECT => (lo.max(slo), hi.max(shi) + k),
                _ => (lo.min(slo) - k, hi.min(shi)),
            };
            let t = stamp.opacity;
            (lo + (alo - lo) * t, hi + (ahi - hi) * t)
        })
    }
}

/// Where an edit from `old` to `new` can change the ground: the boxes of every stamp not the same
/// at the same place in both. `None` when an intersect changed, which reaches the whole terrain.
pub(crate) fn changed(old: &[Stamp], new: &[Stamp], base: Base) -> Option<Vec<(DVec3, DVec3)>> {
    let mut boxes = Vec::new();
    for i in 0..old.len().max(new.len()) {
        let (a, b) = (old.get(i), new.get(i));
        if a == b {
            continue;
        }
        for stamp in [a, b].into_iter().flatten() {
            if !stamp.enabled {
                continue;
            }
            if stamp.operation == OPERATION_INTERSECT {
                return None;
            }
            boxes.push(reach(stamp, base));
        }
    }
    Some(boxes)
}

/// Whether box `min..max` meets box `lo..hi`.
#[cfg(feature = "physics")]
pub(crate) fn overlaps(min: DVec3, max: DVec3, lo: DVec3, hi: DVec3) -> bool {
    min.cmple(hi).all() && max.cmpge(lo).all()
}

/// The box a stamp's shape and its blend stay inside, in the terrain's space.
fn reach(stamp: &Stamp, base: Base) -> (DVec3, DVec3) {
    let placed = place(stamp, base);
    let r = bounding(&placed) + placed.smooth;
    (placed.centre - r, placed.centre + r)
}

/// The boxes every enabled stamp's shape and blend stay inside, in the terrain's space.
pub(crate) fn reaches(stamps: &[Stamp], base: Base) -> impl Iterator<Item = (DVec3, DVec3)> + '_ {
    stamps
        .iter()
        .filter(|stamp| stamp.enabled)
        .map(move |stamp| reach(stamp, base))
}

impl Shape {
    /// With `reach` covering every stamp. Relief and depth stay as authored: grown, they would
    /// put a wide stamp's height around the whole planet (#2055).
    pub(crate) fn hold(mut self, stamps: &[Stamp]) -> Self {
        for (min, max) in reaches(stamps, self.base) {
            self.reach = self.reach.max(min.abs().max(max.abs()).length());
        }
        self
    }
}

/// Where `stamp` stands in the terrain's space: its centre, and its axes as columns — x and z along
/// the ground, turned by `turn`, y the ground's up. What an editor draws it and its gizmo in.
pub fn frame(stamp: &Stamp, base: Base) -> (DVec3, DMat3) {
    let placed = place(stamp, base);
    (placed.centre, placed.turn.transpose())
}

fn place(stamp: &Stamp, base: Base) -> Placed {
    let centre = stamp.position.as_dvec3();
    let up = match base {
        Base::Plane => DVec3::Y,
        Base::Sphere => centre.try_normalize().unwrap_or(DVec3::Y),
    };
    let reference = match up.y.abs() > 0.999 {
        true => DVec3::Z,
        false => DVec3::Y,
    };
    let east = reference.cross(up).normalize();
    let north = east.cross(up);
    let (sin, cos) = f64::from(stamp.turn).to_radians().sin_cos();
    let x = east * cos - north * sin;
    let z = east * sin + north * cos;
    let radius = f64::from(stamp.radius.max(0.0));
    let half = f64::from(stamp.height.max(0.0)) * 0.5;
    let size = match stamp.shape {
        SHAPE_BOX | SHAPE_FIELD => stamp.size.as_dvec3().max(DVec3::ZERO),
        SHAPE_CAPSULE => DVec3::new(radius, (half - radius).max(0.0), 0.0),
        SHAPE_TORUS => DVec3::new(radius, f64::from(stamp.tube.max(0.0)), 0.0),
        SHAPE_CONE => DVec3::new(radius, half, 0.0),
        _ => DVec3::new(radius, 0.0, 0.0),
    };
    Placed {
        field: None,
        volume: 0,
        centre,
        turn: DMat3::from_cols(x, up, z).transpose(),
        shape: stamp.shape,
        operation: stamp.operation,
        size,
        smooth: f64::from(stamp.smooth.max(0.0)),
        opacity: f64::from(stamp.opacity.clamp(0.0, 1.0)),
    }
}

fn record(stamp: &Stamp, placed: &Placed, fine: f64) -> GpuStamp {
    let cell = (placed.centre / fine).floor();
    let rest = placed.centre - cell * fine;
    let row = |r: DVec3| r.as_vec3().to_array();
    GpuStamp {
        centre: cell.as_ivec3().to_array(),
        shape: placed.shape,
        rest: rest.as_vec3().to_array(),
        operation: placed.operation,
        x: row(placed.turn.row(0)),
        smooth: placed.smooth as f32,
        y: row(placed.turn.row(1)),
        opacity: placed.opacity as f32,
        z: row(placed.turn.row(2)),
        layer: stamp.layer.min(crate::LAYERS as u32 - 1),
        size: placed.size.as_vec3().to_array(),
        paint: stamp.paint.clamp(0.0, 1.0),
        field: placed
            .field
            .as_ref()
            .map_or(placed.volume, |(_, index, _)| *index),
        gain: placed
            .field
            .as_ref()
            .map_or(0.0, |(_, _, gain)| *gain as f32),
        pad: [0; 2],
    }
}

/// What a stack's stamps name by asset: the volumes joined into its generator, and its fields.
pub(crate) type Named<'a> = (&'a [Guid], &'a [(Guid, Arc<Field>)]);

/// The generator a stack's volumes were joined into, and the planet index its input reads.
pub(crate) type Joined<'a> = Option<(&'a Generator, u32)>;

/// The shape's SDF over a ball of `reach` around `p`. A volume is bounded by its own range over
/// the ball's box, as a graph's SDF need not be a true distance; the sphere it is kept in by distance.
fn shape_range(stamp: &Placed, p: DVec3, reach: f64, joined: Joined<'_>) -> (f64, f64) {
    let r = stamp.size.x;
    let ball = p.length() - r;
    let (blo, bhi) = (ball - reach, ball + reach);
    if let Some((field, _, gain)) = &stamp.field
        && let Some(range) = crate::field::distance_range(field, p, reach, stamp.size, *gain)
    {
        return range;
    }
    if stamp.shape != SHAPE_VOLUME {
        let s = distance(stamp, p, joined);
        return (s - reach, s + reach);
    }
    // Outside its bounding sphere a volume is at least that far: no interval interpretation, the
    // costliest part of a bound (~240 µs, #2061).
    if blo > 0.0 {
        return (blo, f64::INFINITY);
    }
    let around = (p - DVec3::splat(reach), p + DVec3::splat(reach));
    let (vlo, vhi) = joined
        .and_then(|(generator, planet)| generator.volume_range(stamp.volume, around, r, planet))
        .unwrap_or((f64::NEG_INFINITY, f64::INFINITY));
    (vlo.max(blo), vhi.max(bhi))
}

/// How far from its centre the shape reaches.
fn bounding(stamp: &Placed) -> f64 {
    let s = stamp.size;
    match stamp.shape {
        SHAPE_BOX | SHAPE_FIELD => s.length(),
        SHAPE_CAPSULE | SHAPE_TORUS => s.x + s.y,
        SHAPE_CONE => s.x.hypot(s.y),
        _ => s.x,
    }
}

/// The shape's SDF at `p`, in its own space. Íñigo Quílez's exact primitives.
fn distance(stamp: &Placed, p: DVec3, joined: Joined<'_>) -> f64 {
    let s = stamp.size;
    match stamp.shape {
        SHAPE_BOX => {
            let q = p.abs() - s;
            q.max(DVec3::ZERO).length() + q.max_element().min(0.0)
        }
        SHAPE_FIELD => match &stamp.field {
            Some((field, _, gain)) => crate::field::distance(field, p, s, *gain),
            None => f64::INFINITY,
        },
        SHAPE_CAPSULE => (p - DVec3::Y * p.y.clamp(-s.y, s.y)).length() - s.x,
        SHAPE_TORUS => glam::DVec2::new(p.x.hypot(p.z) - s.x, p.y).length() - s.y,
        SHAPE_CONE => cone(p, s.x, s.y),
        // Without the generator the CPU keeps the bounding sphere.
        SHAPE_VOLUME => {
            let ball = p.length() - s.x;
            let inside = joined
                .and_then(|(generator, planet)| generator.volume(stamp.volume, p, s.x, planet));
            inside.map_or(ball, |v| v.max(ball))
        }
        _ => p.length() - s.x,
    }
}

/// A cone of base radius `r` at `-h` and apex at `+h` (`sdCappedCone` with a zero top).
fn cone(p: DVec3, r: f64, h: f64) -> f64 {
    use glam::DVec2;
    let q = DVec2::new(p.x.hypot(p.z), p.y);
    let k1 = DVec2::new(0.0, h);
    let k2 = DVec2::new(-r, 2.0 * h);
    let cap = if q.y < 0.0 { r } else { 0.0 };
    let ca = DVec2::new(q.x - q.x.min(cap), q.y.abs() - h);
    let t = ((k1 - q).dot(k2) / k2.length_squared().max(f64::MIN_POSITIVE)).clamp(0.0, 1.0);
    let cb = q - k1 + k2 * t;
    let sign = if cb.x < 0.0 && ca.y < 0.0 { -1.0 } else { 1.0 };
    sign * ca.length_squared().min(cb.length_squared()).sqrt()
}

/// Íñigo Quílez's polynomial smooth minimum; `k` 0 is the hard one.
fn smooth_min(a: f64, b: f64, k: f64) -> f64 {
    if !(k > 0.0) {
        return a.min(b);
    }
    let h = (k - (a - b).abs()).max(0.0) / k;
    a.min(b) - h * h * k * 0.25
}

fn smooth_max(a: f64, b: f64, k: f64) -> f64 {
    -smooth_min(-a, -b, k)
}
