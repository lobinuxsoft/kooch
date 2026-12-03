//! Selecting an entity by clicking it in the viewport.

use std::collections::HashMap;

use glam::{Mat3, Mat4, Vec2, Vec3};
use kooch_core::Guid;
use kooch_core::aabb::Aabb;
use kooch_core::resource::Resources;
use kooch_ecs::GlobalTransform;
use kooch_ecs::entity::Entity;
use kooch_ecs::mesh_renderer::MeshRenderer;
use kooch_ecs::query::Query;
use kooch_render::meshlet::MeshletMesh;

/// The entity under `cursor` and how far along the cursor ray it was struck, in world units.
pub(crate) fn entity_hit_at(
    resources: &mut Resources,
    cursor: Vec2,
    viewport_size: Vec2,
) -> Option<(Entity, f32)> {
    surface_at(resources, cursor, viewport_size, &[]).map(|hit| (hit.entity, hit.distance))
}

/// Where the cursor ray meets rendered geometry: what it struck, where, and which way that surface
/// faces.
#[derive(Debug, Clone, Copy)]
pub(crate) struct SurfaceHit {
    pub(crate) entity: Entity,
    /// Distance along the cursor ray, in world units.
    pub(crate) distance: f32,
    pub(crate) point: Vec3,
    /// Unit world-space normal of the surface struck.
    pub(crate) normal: Vec3,
}

/// Every rendered surface under `cursor`, nearest first, skipping `exclude`.
///
/// 🔴 For **selection**, where a mesh inside another has to be reachable (#1539). Everything else
/// wants [`surface_at`]: it prunes a candidate whose box is already further than the best hit so
/// far, and that prune is what keeps a drag cheap. A list cannot prune — the far hits are the
/// answer.
pub(crate) fn entities_at(
    resources: &mut Resources,
    cursor: Vec2,
    viewport_size: Vec2,
) -> Vec<Entity> {
    cast(resources, cursor, viewport_size, &[], Keep::All)
        .into_iter()
        .map(|hit| hit.entity)
        .collect()
}

/// Whether a cast may stop testing what the nearest hit already beats.
#[derive(Clone, Copy, PartialEq)]
enum Keep {
    Nearest,
    All,
}

/// The nearest rendered surface under `cursor`, skipping `exclude`.
///
/// 🔴 **Rendered meshes, not colliders.** A blockout entity need not have a collider yet, and a
/// snap that only worked on things with physics would be a trap in the exact scene it is for
/// (#1435). Every mesh answers from its own triangles: the box is only the rejection test that
/// decides which ones are worth testing exactly.
///
/// 🔴 `exclude` is not optional in practice — a drag that raycasts the thing it is moving snaps it
/// to itself and sticks there. It is a list because an imported model's mesh usually hangs off a
/// CHILD of the entity being dragged, and excluding the parent alone leaves the drag snapping to
/// its own geometry.
pub(crate) fn surface_at(
    resources: &mut Resources,
    cursor: Vec2,
    viewport_size: Vec2,
    exclude: &[Entity],
) -> Option<SurfaceHit> {
    cast(resources, cursor, viewport_size, exclude, Keep::Nearest)
        .into_iter()
        .next()
}

/// Every surface the cursor ray meets, nearest first.
fn cast(
    resources: &mut Resources,
    cursor: Vec2,
    viewport_size: Vec2,
    exclude: &[Entity],
    keep: Keep,
) -> Vec<SurfaceHit> {
    let Some((camera, transform)) = crate::gizmos::active_camera(resources) else {
        return Vec::new();
    };
    let Some(ray) = kooch_render::projection::viewport_cursor_to_ray(
        cursor,
        viewport_size,
        transform.matrix,
        camera.fov.to_radians(),
        camera.near,
    ) else {
        return Vec::new();
    };

    // Collected before resolving any asset: loading a mesh takes
    // `&mut Resources` and the query holds a borrow of it.
    let candidates = visible_meshes(resources);

    // 🔴 Two passes, because resolving a mesh needs `&mut Resources` and reading its triangles
    // needs a borrow of the asset store that lives across the whole test. One pass cannot hold
    // both, and loading a mesh lazily inside the test loop is what the borrow checker was
    // objecting to.
    //
    // One entry per distinct mesh rather than per entity — a hundred instances of one tree share a
    // shape.
    let mut shapes: HashMap<Guid, Option<Shape>> = HashMap::new();
    for (entity, mesh, _) in &candidates {
        if !shapes.contains_key(mesh) {
            shapes.insert(*mesh, resolve_shape(resources, *entity, *mesh));
        }
    }

    let mut hits: Vec<SurfaceHit> = Vec::new();
    let mut best = f32::INFINITY;
    for (entity, mesh, to_world) in candidates {
        if exclude.contains(&entity) {
            continue;
        }
        let Some(shape) = shapes.get(&mesh).copied().flatten() else {
            continue;
        };
        // The box first, always: it rejects most of the scene for the price of six comparisons,
        // and the triangle test below only runs on what survives.
        let Some(entry) = hit_distance(shape.aabb, to_world, ray.origin, ray.direction) else {
            continue;
        };
        // Only when one answer is wanted. Keeping the list, the candidates this would skip are
        // precisely the ones behind the front mesh — the point of asking.
        if keep == Keep::Nearest && best < entry {
            continue;
        }
        let Some((distance, local_normal)) =
            exact_hit(resources, shape, to_world, ray.origin, ray.direction)
        else {
            continue;
        };
        best = best.min(distance);
        hits.push(SurfaceHit {
            entity,
            distance,
            point: ray.origin + ray.direction * distance,
            // The inverse transpose, because a normal is a covector: under a non-uniform scale the
            // matrix that moves the surface tilts its normal the wrong way.
            normal: (normal_matrix(to_world) * local_normal).normalize_or(Vec3::Y),
        });
    }
    // A planet's blocks are GPU meshes with no CPU triangles (#2002). The visibility buffer says
    // what is drawn under the cursor at any distance (#2110); the generator's march only answers
    // where it cannot: a pick not back yet, or ground behind a mesh.
    let forward = transform.matrix.transform_vector3(Vec3::NEG_Z);
    let along = ray.direction.dot(forward.normalize_or_zero());
    let grounds = match drawn(resources, cursor / viewport_size, viewport_size) {
        Drawn::Ground(depth) if along > 1e-4 => {
            match kooch_terrain::ground_at(resources, ray.origin, ray.direction, depth / along) {
                Some(ground) => vec![ground],
                None => kooch_terrain::ground_hits(resources, ray.origin, ray.direction),
            }
        }
        Drawn::Sky => Vec::new(),
        _ => kooch_terrain::ground_hits(resources, ray.origin, ray.direction),
    };
    for ground in grounds {
        if exclude.contains(&ground.entity) {
            continue;
        }
        hits.push(SurfaceHit {
            entity: ground.entity,
            distance: ground.distance,
            point: ray.origin + ray.direction * ground.distance,
            normal: ground.normal,
        });
    }
    hits.sort_by(|a, b| a.distance.total_cmp(&b.distance));
    hits
}

/// How far, in viewport pixels, the cursor may be from where the last pick asked, and the pick
/// still describe it. The answer lands a few frames late; a hand at rest has not moved.
const PICKED_SPOT: f32 = 2.0;

/// What the view drew under the cursor, as far as the last pick knows.
enum Drawn {
    /// A planet's ground, this far along the view axis.
    Ground(f32),
    /// Nothing.
    Sky,
    /// A mesh in front, or no answer for this spot yet.
    Unknown,
}

fn drawn(resources: &Resources, at: Vec2, viewport_size: Vec2) -> Drawn {
    let Some(pick) = resources.get::<kooch_render::meshlet::CursorPick>() else {
        return Drawn::Unknown;
    };
    let off = ((pick.at - at) * viewport_size).length();
    if !(off <= PICKED_SPOT) {
        return Drawn::Unknown;
    }
    match pick.hit {
        None => Drawn::Sky,
        Some(hit) if hit.region && hit.depth > 0.0 => Drawn::Ground(hit.depth),
        Some(_) => Drawn::Unknown,
    }
}

/// A mesh resolved to something a ray can be tested against: its box, and where its triangles are.
#[derive(Debug, Clone, Copy)]
struct Shape {
    aabb: Aabb,
    triangles: Triangles,
}

/// Which store a mesh's triangles come from.
#[derive(Debug, Clone, Copy)]
enum Triangles {
    /// A block authored in the editor. Its faces are the shape (#1118), and since #1452 they are
    /// on the entity rather than in an asset store — so this names the entity, not a handle.
    Block(Entity),
    /// A mesh bent along a curve (#1446). Generated, so there is no file and no handle either —
    /// the CPU copy lives in `BentMeshes`, keyed by the entity that owns it.
    Bent(Entity),
    /// An imported mesh. LOD 0 of its meshlet chain is the shape.
    Meshlet(kooch_core::assets::Handle<MeshletMesh>),
}

/// Where the ray truly meets `shape`, with the local normal of what it struck.
///
/// 🔴 Triangles, never the box. A sphere's box answers a ray a long way from the sphere, and a snap
/// that trusts it puts things in mid air (#1435). Picking tolerated it because selecting roughly
/// the right object is still the right object; placing on it does not.
fn exact_hit(
    resources: &Resources,
    shape: Shape,
    to_world: Mat4,
    origin: Vec3,
    direction: Vec3,
) -> Option<(f32, Vec3)> {
    let to_local = to_world.inverse();
    if !to_local.is_finite() {
        return None;
    }
    // Unnormalised local direction, so `t` stays comparable with the world-space box distances
    // every other candidate is measured in.
    let origin = to_local.transform_point3(origin);
    let direction = to_local.transform_vector3(direction);

    match shape.triangles {
        Triangles::Block(entity) => {
            let block = block_of(resources, entity)?;
            let hit = kooch_blockmesh::face_at(&block, origin, direction)?;
            Some((
                hit.distance,
                block.face_normal(hit.element as usize).unwrap_or(Vec3::Y),
            ))
        }
        Triangles::Bent(entity) => {
            let bent = resources.get::<kooch_blockmesh::BentMeshes>()?;
            let hit = kooch_render::meshlet::ray_hit(bent.get(entity)?, origin, direction)?;
            Some((hit.distance, hit.normal))
        }
        Triangles::Meshlet(handle) => {
            let assets = resources.get::<kooch_core::assets::Assets<MeshletMesh>>()?;
            let mesh = assets.get(handle)?;
            let hit = kooch_render::meshlet::ray_hit(mesh, origin, direction)?;
            Some((hit.distance, hit.normal))
        }
    }
}

/// World matrix for normals: the inverse transpose of the upper 3x3, falling back to the basis
/// itself where it cannot be inverted.
fn normal_matrix(to_world: Mat4) -> Mat3 {
    let basis = Mat3::from_mat4(to_world);
    match basis.determinant().abs() > 1e-12 {
        true => basis.inverse().transpose(),
        false => basis,
    }
}

/// Every entity the render pass would draw, with its mesh and its world
/// matrix.
fn visible_meshes(resources: &Resources) -> Vec<(Entity, Guid, Mat4)> {
    let query = Query::<(&MeshRenderer, &GlobalTransform)>::new(resources);
    let mut out = Vec::new();
    query.for_each_entity(|entity, (renderer, transform)| {
        // The same flag the render pass reads. Picking something invisible
        // would select an entity the user cannot see at the point they
        // clicked.
        if !renderer.visible {
            return;
        }
        if let Some(mesh) = renderer.mesh {
            out.push((entity, mesh, transform.matrix));
        }
    });
    out
}

/// A mesh resolved to its box and its triangles, loading it if this is the first ask.
///
/// 🔴 **The one place that knows where geometry can live.** There are three stores — the `Block`
/// component (#1452), the bent meshes a curve generates (#1446) and the asset server — and a
/// caller that remembers only two silently drops whatever is in the third: not clickable, not
/// frameable, with nothing failing (#1537). Every reader goes through here.
fn resolve_shape(resources: &mut Resources, entity: Entity, mesh: Guid) -> Option<Shape> {
    // A block first, because it has no file to load. Its renderer names a GUID derived from the
    // entity, and asking the server for that produces nothing.
    if let Some(aabb) = block_bounds(resources, entity) {
        return Some(Shape {
            aabb,
            triangles: Triangles::Block(entity),
        });
    }
    // Then a bent mesh, for the same reason: its GUID is synthetic too.
    if let Some(aabb) = bent_bounds(resources, entity) {
        return Some(Shape {
            aabb,
            triangles: Triangles::Bent(entity),
        });
    }

    let mut server = resources.remove::<kooch_core::asset_loader::AssetServer>()?;
    let handle = server.load_by_guid::<MeshletMesh>(mesh, resources).ok();
    resources.insert(server);

    let handle = handle?;
    let assets = resources.get::<kooch_core::assets::Assets<MeshletMesh>>()?;
    let aabb = assets.get(handle)?.aabb;
    Some(Shape {
        // Two `Aabb` types exist — `kooch_render`'s carries mesh bounds and `kooch_core`'s carries
        // the tested slab intersection. Converting is cheaper than a third copy of the same six
        // lines of ray maths.
        aabb: Aabb::new(aabb.min, aabb.max),
        triangles: Triangles::Meshlet(handle),
    })
}

/// The box a bent mesh occupies in its own space.
fn bent_bounds(resources: &Resources, entity: Entity) -> Option<Aabb> {
    let bent = resources.get::<kooch_blockmesh::BentMeshes>()?;
    let aabb = bent.get(entity)?.aabb;
    Some(Aabb::new(aabb.min, aabb.max))
}

/// The mesh's local-space bounds, from whichever of the three stores holds it.
fn local_bounds(resources: &mut Resources, entity: Entity, mesh: Guid) -> Option<Aabb> {
    Some(resolve_shape(resources, entity, mesh)?.aabb)
}

/// The world-space box `entity`'s visual mesh occupies.
pub(crate) fn entity_bounds(resources: &mut Resources, entity: Entity) -> Option<(Vec3, Vec3)> {
    let (mesh, to_world) = visible_meshes(resources)
        .into_iter()
        .find(|(candidate, _, _)| *candidate == entity)
        .map(|(_, mesh, to_world)| (mesh, to_world))?;
    let aabb = local_bounds(resources, entity, mesh)?;

    // Every corner through the transform, not the two extremes: a
    // rotated box's min and max are not its rotated min and max, and
    // framing from those two alone clips the corners that stick out.
    let mut min = Vec3::splat(f32::INFINITY);
    let mut max = Vec3::splat(f32::NEG_INFINITY);
    for index in 0..8u32 {
        let corner = Vec3::new(
            if index & 1 == 0 {
                aabb.min.x
            } else {
                aabb.max.x
            },
            if index & 2 == 0 {
                aabb.min.y
            } else {
                aabb.max.y
            },
            if index & 4 == 0 {
                aabb.min.z
            } else {
                aabb.max.z
            },
        );
        let world = to_world.transform_point3(corner);
        min = min.min(world);
        max = max.max(world);
    }
    Some((min, max))
}

/// How far `entity`'s geometry reaches along world `direction`: `max(p · direction)` over its
/// surface, measured from the world origin.
///
/// 🔴 The mesh, not its box. Along an axis the two agree; in a diagonal direction a box answers
/// with its corner, and anything resting on that answer floats (#1455).
pub(crate) fn surface_support(
    resources: &mut Resources,
    entity: Entity,
    direction: Vec3,
) -> Option<f32> {
    let (mesh, to_world) = visible_meshes(resources)
        .into_iter()
        .find(|(candidate, _, _)| *candidate == entity)
        .map(|(_, mesh, to_world)| (mesh, to_world))?;
    let shape = resolve_shape(resources, entity, mesh)?;

    // `(M v + t) · d == v · (Mᵀ d) + t · d`, so the whole walk stays in the mesh's own space for
    // the price of one matrix-vector product instead of a transform per vertex.
    let local = Mat3::from_mat4(to_world).transpose() * direction;
    let origin = to_world.w_axis.truncate().dot(direction);

    let reach = match shape.triangles {
        Triangles::Block(entity) => block_of(resources, entity)?
            .positions()
            .iter()
            .map(|corner| corner.dot(local))
            .fold(f32::NEG_INFINITY, f32::max),
        Triangles::Bent(entity) => {
            let bent = resources.get::<kooch_blockmesh::BentMeshes>()?;
            kooch_render::meshlet::support(bent.get(entity)?, local)?
        }
        Triangles::Meshlet(handle) => {
            let assets = resources.get::<kooch_core::assets::Assets<MeshletMesh>>()?;
            kooch_render::meshlet::support(assets.get(handle)?, local)?
        }
    };
    reach.is_finite().then_some(origin + reach)
}

/// The mesh's local-space box, for a reader that holds `&Resources` and cannot load.
///
/// Nothing loaded, nothing drawn: a visualizer runs while the asset may still be in flight, and a
/// box around the origin is worse than no box at all.
pub(crate) fn mesh_bounds(resources: &Resources, entity: Entity, mesh: Guid) -> Option<Aabb> {
    if let Some(bounds) = block_bounds(resources, entity) {
        return Some(bounds);
    }
    let path = resources
        .get::<kooch_core::asset_database::AssetDatabase>()?
        .entry(mesh)?
        .path
        .clone();
    let handle = resources
        .get::<kooch_core::asset_loader::AssetServer>()?
        .get_cached::<MeshletMesh>(path)?;
    let aabb = resources
        .get::<kooch_core::assets::Assets<MeshletMesh>>()?
        .get(handle)?
        .aabb;
    Some(Aabb::new(aabb.min, aabb.max))
}

/// The block `entity` carries, if it carries one.
fn block_of(resources: &Resources, entity: Entity) -> Option<kooch_blockmesh::BlockMesh> {
    Some(
        resources
            .get::<kooch_ecs::component::ComponentRegistry>()?
            .get_cpu::<kooch_blockmesh::Block>()?
            .get(entity)?
            .mesh
            .clone(),
    )
}

/// The bounds of a block's authoring mesh, if this entity has one.
fn block_bounds(resources: &Resources, entity: Entity) -> Option<Aabb> {
    let block = block_of(resources, entity)?;
    let positions = block.positions();
    let (first, rest) = positions.split_first()?;

    let mut min = *first;
    let mut max = *first;
    for position in rest {
        min = min.min(*position);
        max = max.max(*position);
    }
    Some(Aabb::new(min, max))
}

/// Distance along the world ray at which it enters `aabb`, or `None`.
fn hit_distance(aabb: Aabb, to_world: Mat4, origin: Vec3, direction: Vec3) -> Option<f32> {
    let to_local = to_world.inverse();
    if !to_local.is_finite() {
        return None;
    }
    let local_origin = to_local.transform_point3(origin);
    let local_direction = to_local.transform_vector3(direction);
    let (near, far) = aabb.ray_intersect(local_origin, local_direction)?;
    // `near < 0` means the camera is inside the box; the surface the ray
    // actually reaches is the far one. Both behind means the box is behind
    // the camera and was never clicked.
    match (near >= 0.0, far >= 0.0) {
        (true, _) => Some(near),
        (false, true) => Some(far),
        (false, false) => None,
    }
}

#[cfg(test)]
mod tests;
