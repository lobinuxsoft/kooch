//! Each planet's stamp stack (#1954): rebuilt when its list changes, and only the blocks the change
//! reaches forgotten and generated again.

use std::sync::Arc;

use super::{Found, PlanetTerrain};
use crate::Shape;
use crate::lod::Base;
use crate::stamp::{Stack, changed};

/// Brings every placed planet's stack up to its `Terrain::stamps`.
pub(super) fn sync_stacks(state: &mut PlanetTerrain, placed: &[Option<usize>], found: &[Found]) {
    for (index, at) in placed.iter().enumerate() {
        let Some(planet) = at.and_then(|at| found.get(at)) else {
            continue;
        };
        if state.stacks.len() <= index {
            state
                .stacks
                .resize_with(index + 1, || Arc::new(Stack::default()));
        }
        let stamps = &planet.planet.stamps;
        let base = state
            .sources
            .get(index)
            .and_then(Option::as_deref)
            .map_or(Base::Sphere, Base::of);
        let old = Arc::clone(&state.stacks[index]);
        let volumes = state.volumes.get(index).cloned().unwrap_or_default();
        let fields = state.fields.get(index).cloned().unwrap_or_default();
        let same_fields = old.fields.len() == fields.len()
            && old
                .fields
                .iter()
                .zip(&fields)
                .all(|(a, b)| a.0 == b.0 && a.1.same(&b.1));
        if old.stamps != *stamps || old.volumes != volumes || !same_fields {
            let shape = Shape::new(&planet.planet, base);
            let revision = old.revision.wrapping_add(1);
            let stack = Stack::new(stamps, (&volumes, &fields), base, shape.voxel, revision);
            state.stacks[index] = Arc::new(stack);
            // A field that loads or reloads changes every stamp that samples it.
            let boxes = match same_fields {
                true => changed(&old.stamps, stamps, base),
                false => None,
            };
            forget(state, index as u32, boxes);
        }
        if let Some(runtime) = &mut state.runtime {
            let stack = &state.stacks[index];
            runtime.set_stamps(index as u32, &stack.gpu, &stack.fields);
        }
    }
}

/// Generates again what `planet` holds inside `boxes` (everything for `None`), as one change: the
/// old mesh stays drawn until the new one is ready.
fn forget(state: &mut PlanetTerrain, planet: u32, boxes: Option<Vec<(glam::DVec3, glam::DVec3)>>) {
    if boxes.as_ref().is_some_and(Vec::is_empty) {
        return;
    }
    if let Some(runtime) = &mut state.runtime {
        runtime.edit(planet, boxes.as_deref());
    }
}
