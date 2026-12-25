//! The tables the CPU uploads each frame (#2076): every f64 quantity is narrowed here, after the
//! large terms cancel, so the GPU never subtracts two planet radii in f32.

use glam::{DMat3, DVec3, Mat4};
use kooch_ecs::hierarchy::{GridCell, WorldOrigin};

use super::layout::{
    Eye, LEVELS, Level, MAX_VIEWS, P_ALIVE, P_PLACED, P_PLANE, P_POSED, P_SMALL, Planet, StampBox,
    ViewCell,
};
use crate::lod::{Base, bounding, deep_level, outer, root_level, snapped_viewers, voxel_size};
use crate::sync::{FLOOR, Found};
use crate::{BLOCK_SAMPLES, Planets, Shape, View};

/// The f32 slack of the band and core tests, over the ground's reach: a few ulps a planet out.
const SLACK: f64 = 4e-6;

/// What a frame's tables are made of.
pub(crate) struct Scene<'a> {
    pub planets: &'a Planets,
    pub placed: &'a [Option<usize>],
    pub found: &'a [Found],
    pub origin: WorldOrigin,
    pub view: &'a View,
    /// Per planet: its generator's revision, its generate pass and its stamps' range.
    pub revisions: &'a [u32],
    pub passes: &'a [u32],
    pub stamps: &'a [[u32; 2]],
    /// Boxes edited since the last frame, per planet, in planet space.
    pub edits: &'a [(u32, DVec3, DVec3)],
    /// Every planet's LOD distance is scaled by this while memory is short (#2114).
    pub lod_scale: f32,
}

/// Where a planet stood, to tell a move of the planet from a move of the world origin.
#[derive(Clone, Copy, PartialEq)]
struct Stand {
    world: Mat4,
    at: DVec3,
    cell: GridCell,
}

#[derive(Default)]
pub(crate) struct Tables {
    pub planets: Vec<Planet>,
    pub levels: Vec<Level>,
    pub views: Vec<ViewCell>,
    pub eyes: Vec<Eye>,
    pub boxes: Vec<StampBox>,
    pub edits: u32,
    pub max_root: u32,
    /// Some planet's rows need placing again.
    pub placed: bool,
    stands: Vec<Option<Stand>>,
    origin: Option<WorldOrigin>,
}

impl Tables {
    pub fn fill(&mut self, scene: &Scene) {
        let count = scene.placed.len();
        let views = scene.planets.views.min(MAX_VIEWS);
        let snapped = snapped_viewers(scene.planets);
        self.planets.clear();
        self.levels.clear();
        self.levels.resize(count * LEVELS, Level::default());
        self.views.clear();
        self.views
            .resize(count * MAX_VIEWS * LEVELS, ViewCell::default());
        self.eyes.clear();
        self.eyes.resize(count * MAX_VIEWS, Eye::default());
        self.boxes.clear();
        self.boxes.extend(
            scene
                .edits
                .iter()
                .map(|&(planet, lo, hi)| boxed(lo, hi, planet, 0.0)),
        );
        self.edits = scene.edits.len() as u32;
        let moved_origin = self.origin != Some(scene.origin);
        self.origin = Some(scene.origin);
        self.stands.resize(count, None);
        self.placed = false;
        for p in 0..count {
            let found = scene.placed[p].and_then(|at| scene.found.get(at));
            let shape = scene.planets.shape.get(p).copied();
            let (Some(found), Some(shape)) = (found, shape) else {
                self.stands[p] = None;
                self.planets.push(Planet::default());
                continue;
            };
            let stand = Stand {
                world: found.world,
                at: found.at,
                cell: found.cell,
            };
            let posed = self.stands[p] != Some(stand);
            self.stands[p] = Some(stand);
            let eyes: Vec<DVec3> = (0..views)
                .filter_map(|v| snapped.get(p * scene.planets.views + v).copied())
                .filter(|v| v.is_finite())
                .collect();
            let mut planet = self.planet(scene, p, &shape, &eyes);
            if posed || moved_origin {
                planet.flags |= P_PLACED;
                self.placed = true;
            }
            if posed {
                planet.flags |= P_POSED;
            }
            planet.turn = turn(found.world);
            self.max_root = self.max_root.max(planet.root);
            let origin = origin_in(found, scene.origin);
            for level in 0..=planet.root.min(LEVELS as u32 - 1) {
                self.levels[p * LEVELS + level as usize] = level_row(&shape, level, origin);
                for (v, &eye) in eyes.iter().enumerate() {
                    let at = (p * MAX_VIEWS + v) * LEVELS + level as usize;
                    self.views[at] = view_cell(&shape, level, eye);
                }
            }
            for (v, &eye) in eyes.iter().enumerate() {
                let cone = scene
                    .planets
                    .cones(p)
                    .get(v)
                    .copied()
                    .unwrap_or(crate::Cone::ALL);
                self.eyes[p * MAX_VIEWS + v] = eye_row(&shape, eye, cone);
            }
            self.planets.push(planet);
        }
    }

    fn planet(&mut self, scene: &Scene, p: usize, shape: &Shape, eyes: &[DVec3]) -> Planet {
        let reach = outer(shape);
        let margin = (bounding(shape) * SLACK) as f32;
        let first = self.boxes.len() as u32;
        let [from, count] = scene.planets.stamped.get(p).copied().unwrap_or_default();
        let held = scene
            .planets
            .boxes
            .get(from as usize..(from + count) as usize);
        self.boxes.extend(
            held.unwrap_or_default()
                .iter()
                .map(|[lo, hi]| boxed(*lo, *hi, p as u32, f64::from(margin))),
        );
        let distance = eyes
            .iter()
            .map(|e| e.length())
            .fold(f64::INFINITY, f64::min);
        let small = distance > reach
            && 2.0 * reach / distance * scene.view.proj_scale < scene.view.impostor_px;
        let mut flags = P_ALIVE;
        if shape.base == Base::Plane {
            flags |= P_PLANE;
        }
        if small {
            flags |= P_SMALL;
        }
        let [stamps_first, stamps_count] = scene.stamps.get(p).copied().unwrap_or_default();
        Planet {
            radius: shape.radius as f32,
            extent: shape.extent as f32,
            relief: shape.relief as f32,
            depth: shape.depth as f32,
            voxel: shape.voxel as f32,
            lod: shape.lod_distance as f32 * scene.lod_scale,
            reach: shape.reach as f32,
            flags,
            root: u32::from(root_level(shape)),
            deep: u32::from(deep_level(shape)),
            revision: scene.revisions.get(p).copied().unwrap_or(0) & 0x7fff_ffff,
            pass_index: scene.passes.get(p).copied().unwrap_or(0),
            views: eyes.len() as u32,
            boxes: first,
            box_count: self.boxes.len() as u32 - first,
            floor: FLOOR,
            turn: [[0.0; 4]; 3],
            margin,
            row_template: p as u32,
            stamps_first,
            stamps_count,
        }
    }
}

fn boxed(lo: DVec3, hi: DVec3, planet: u32, margin: f64) -> StampBox {
    StampBox {
        lo: (lo - DVec3::splat(margin)).as_vec3().to_array(),
        planet,
        hi: (hi + DVec3::splat(margin)).as_vec3().to_array(),
        _pad: 0,
    }
}

/// Rotation · scale by column: what turns planet space into the world.
fn turn(world: Mat4) -> [[f32; 4]; 3] {
    let column = |c: glam::Vec4| [c.x, c.y, c.z, 0.0];
    [
        column(world.x_axis),
        column(world.y_axis),
        column(world.z_axis),
    ]
}

/// The world origin in planet space, in f64: the planet's centre from it is exact, then turned back.
fn origin_in(found: &Found, origin: WorldOrigin) -> DVec3 {
    let centre = found.at - origin.from(Some(&found.cell));
    let turn = DMat3::from_mat4(found.world.as_dmat4());
    match turn.determinant().abs() > 0.0 {
        true => turn.inverse() * -centre,
        false => DVec3::ZERO,
    }
}

fn level_row(shape: &Shape, level: u32, origin: DVec3) -> Level {
    let voxel = voxel_size(shape, level as u8);
    let side = voxel * BLOCK_SAMPLES as f64;
    let cell = (origin / side).floor();
    let k = (shape.radius / voxel).powi(2);
    let whole = k.floor();
    let bits = whole.min(u64::MAX as f64) as u64;
    Level {
        origin_cell: cell.as_ivec3().to_array(),
        side: side as f32,
        origin_frac: (origin - cell * side).as_vec3().to_array(),
        voxel: voxel as f32,
        k_hi: (bits >> 32) as u32,
        k_lo: bits as u32,
        k_frac: (k - whole) as f32,
        _pad: 0,
    }
}

fn view_cell(shape: &Shape, level: u32, eye: DVec3) -> ViewCell {
    let side = voxel_size(shape, level as u8) * BLOCK_SAMPLES as f64;
    let cell = (eye / side).floor();
    ViewCell {
        cell: cell.as_ivec3().to_array(),
        _pad0: 0,
        frac: (eye - cell * side).as_vec3().to_array(),
        _pad1: 0,
    }
}

/// Mirrors `beyond_horizon`'s horizon in lod/shell.rs; negative where the core hides nothing.
fn eye_row(shape: &Shape, eye: DVec3, cone: crate::Cone) -> Eye {
    let core = shape.core;
    let rise = eye.length_squared() - core * core;
    let top = outer(shape);
    let horizon = match core > 0.0 && rise > 0.0 && shape.base == Base::Sphere {
        true => rise.sqrt() + (top * top - core * core).max(0.0).sqrt(),
        false => -1.0,
    };
    Eye {
        centre: (-eye).as_vec3().to_array(),
        horizon: horizon as f32,
        axis: cone.axis.as_vec3().to_array(),
        cos: cone.cos as f32,
        sin: cone.sin as f32,
        core: core as f32,
        _pad: [0; 2],
    }
}
