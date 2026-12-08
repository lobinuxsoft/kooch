//! Every row as the shadow caches see it, worked from the rows that changed (#2014): a world-space
//! sphere, and a stamp that changes whenever the row does, in place of a hash of its bytes.

use glam::{DVec3, Vec3};

use super::room::shed_half;
use super::scene::{INSTANCE_EMPTY, INSTANCE_MASKED, INSTANCE_TRANSPARENT, MeshInstance};
use crate::shadow::InstanceBounds;

const SEE_THROUGH: u32 = INSTANCE_TRANSPARENT | INSTANCE_MASKED;

#[derive(Default)]
pub(crate) struct Casters {
    /// Row `base + k`'s sphere at `k`: the region's leading rows are the GPU's, never diffed (#2086).
    bounds: Vec<InstanceBounds>,
    base: u32,
    /// Each row's mesh and flags, beside `bounds`: a re-set row with them unchanged only moved.
    shape: Vec<[u32; 2]>,
    /// Rows that may cover with time, checked every frame.
    see_through: Vec<u32>,
    stamp: u64,
    moved: Vec<[f32; 4]>,
    /// How many of `moved` the scene's rows gave; the rest the region's producer did.
    scene_moved: u32,
    /// The floating origin the bounds are relative to.
    origin: DVec3,
}

impl Casters {
    /// Updates the rows in `changed` (ascending, all at or past `base`), drops those past the end,
    /// and re-stamps every
    /// see-through row `animated` says covers with time: its pages and cube faces redraw, or its
    /// shadow freezes at the frame they were cached (#1224). A rebase to `origin` moves no caster:
    /// the kept bounds follow it, and a row whose only change is the shift reaches no page (#2009).
    pub fn update(
        &mut self,
        rows: &[MeshInstance],
        base: u32,
        changed: &[u32],
        origin: DVec3,
        sphere: impl Fn(&MeshInstance) -> (Vec3, f32),
        animated: impl Fn(&MeshInstance) -> bool,
    ) {
        shed_half(&mut self.moved);
        self.moved.clear();
        let shift = (self.origin - origin).as_vec3();
        self.origin = origin;
        if shift != Vec3::ZERO {
            for bounds in &mut self.bounds {
                bounds.center += shift;
            }
        }
        if base != self.base {
            // A new region size starts the scene rows over: every one is in `changed` again.
            for gone in self.bounds.drain(..) {
                push(&mut self.moved, gone);
            }
            self.shape.clear();
            self.see_through.clear();
            self.base = base;
        }
        let first = base as usize;
        let kept = rows.len().saturating_sub(first).min(self.bounds.len());
        self.shape.truncate(kept);
        for gone in self.bounds.drain(kept..) {
            push(&mut self.moved, gone);
        }
        self.see_through.retain(|&i| (i as usize) < rows.len());
        for &i in changed {
            let (Some(row), Some(k)) = (rows.get(i as usize), (i as usize).checked_sub(first))
            else {
                continue;
            };
            let (center, radius) = match row.flags & INSTANCE_EMPTY {
                0 => sphere(row),
                _ => (Vec3::ZERO, 0.0),
            };
            let shape = [row.mesh_id, row.flags];
            let kept = self.shape.get(k) == Some(&shape);
            match self.bounds.get_mut(k) {
                Some(was) if kept && shift != Vec3::ZERO && same(was, center, radius) => {
                    was.center = center;
                }
                Some(was) => {
                    if let Some(at) = self.shape.get_mut(k) {
                        *at = shape;
                    }
                    self.stamp += 1;
                    let now = InstanceBounds {
                        center,
                        radius,
                        hash: self.stamp,
                    };
                    push(&mut self.moved, std::mem::replace(was, now));
                    push(&mut self.moved, now);
                }
                None => {
                    // Every row past the old end changed, so this pads nothing unless one did not.
                    self.bounds.resize(k, InstanceBounds::default());
                    self.shape.resize(k, [u32::MAX; 2]);
                    self.shape.push(shape);
                    self.stamp += 1;
                    let now = InstanceBounds {
                        center,
                        radius,
                        hash: self.stamp,
                    };
                    self.bounds.push(now);
                    push(&mut self.moved, now);
                }
            }
            let listed = self.see_through.binary_search(&i);
            match (row.flags & SEE_THROUGH != 0, listed) {
                (true, Err(at)) => self.see_through.insert(at, i),
                (false, Ok(at)) => {
                    self.see_through.remove(at);
                }
                _ => {}
            }
        }
        for &i in &self.see_through {
            let at = (i as usize).checked_sub(first);
            let (Some(row), Some(bounds)) = (
                rows.get(i as usize),
                at.and_then(|k| self.bounds.get_mut(k)),
            ) else {
                continue;
            };
            if animated(row) {
                self.stamp += 1;
                bounds.hash = self.stamp;
                push(&mut self.moved, *bounds);
            }
        }
        self.scene_moved = self.moved.len() as u32;
        shed_half(&mut self.bounds);
        shed_half(&mut self.shape);
        shed_half(&mut self.see_through);
    }

    /// One per row from [`Self::base`], in row order.
    pub fn bounds(&self) -> &[InstanceBounds] {
        &self.bounds
    }

    /// Row `row`'s sphere centre, or the origin for a row it holds none for.
    pub fn centre(&self, row: usize) -> Vec3 {
        row.checked_sub(self.base as usize)
            .and_then(|k| self.bounds.get(k))
            .map_or(Vec3::ZERO, |b| b.center)
    }

    /// This frame's moved-caster spheres, old and new bounds alike, for the page cache (#477).
    pub fn extend_moved(&mut self, spheres: impl IntoIterator<Item = [f32; 4]>) {
        self.moved.extend(spheres);
    }

    pub fn moved(&self) -> &[[f32; 4]] {
        &self.moved
    }

    /// This frame's moved spheres, `[scene, terrain]`.
    pub fn moved_counts(&self) -> [u32; 2] {
        let all = self.moved.len() as u32;
        [self.scene_moved, all.saturating_sub(self.scene_moved)]
    }
}

/// Whether a re-set row landed where its kept bounds already are: the f32 rounding of a rebase,
/// a few ulps of the centre, is not a move.
fn same(was: &InstanceBounds, center: Vec3, radius: f32) -> bool {
    let slack = 1e-3 + center.abs().max_element() * 4e-7;
    was.center.distance(center) <= slack && (was.radius - radius).abs() <= slack
}

/// An empty row reaches nothing, so it moves no page.
fn push(moved: &mut Vec<[f32; 4]>, bounds: InstanceBounds) {
    if bounds.radius > 0.0 {
        let c = bounds.center;
        moved.push([c.x, c.y, c.z, bounds.radius]);
    }
}

#[cfg(test)]
mod tests;
