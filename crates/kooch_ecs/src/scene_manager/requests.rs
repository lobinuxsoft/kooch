//! Scene changes a game asks for (#1920), applied at the end of the frame: a world despawned while
//! the systems of the same stage still iterate it is left half-built.

use kooch_core::Guid;
use kooch_core::asset_database::AssetDatabase;
use kooch_core::resource::Resources;

use super::SceneManager;

/// One change, naming the scene by its asset Guid.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SceneRequest {
    Load(Guid),
    Add(Guid),
    Close(Guid),
}

/// The changes asked for this frame, in order.
#[derive(Debug, Default)]
pub struct SceneRequests(Vec<SceneRequest>);

/// Replaces every open scene with `scene`. What the old scenes held is released.
pub fn load_scene(resources: &mut Resources, scene: Guid) {
    push(resources, SceneRequest::Load(scene));
}

/// Opens `scene` beside the open ones.
pub fn add_scene(resources: &mut Resources, scene: Guid) {
    push(resources, SceneRequest::Add(scene));
}

/// Closes every open copy of `scene`, despawning only its entities.
pub fn close_scene(resources: &mut Resources, scene: Guid) {
    push(resources, SceneRequest::Close(scene));
}

fn push(resources: &mut Resources, request: SceneRequest) {
    if resources.get::<SceneRequests>().is_none() {
        resources.insert(SceneRequests::default());
    }
    if let Some(requests) = resources.get_mut::<SceneRequests>() {
        requests.0.push(request);
    }
}

/// Applies the frame's scene changes. Runs at `Stage::Last`.
pub fn apply_scene_requests(resources: &mut Resources) {
    let Some(requests) = resources
        .get_mut::<SceneRequests>()
        .map(|r| std::mem::take(&mut r.0))
    else {
        return;
    };
    if requests.is_empty() {
        return;
    }
    let Some(mut manager) = resources.remove::<SceneManager>() else {
        tracing::error!(target: "kooch_ecs::scene", "scene change: no SceneManager");
        return;
    };
    let mut released = false;
    for request in requests {
        released |= apply(&mut manager, request, resources);
    }
    resources.insert(manager);
    crate::scene::propagate::refresh_all(resources);
    if released {
        let took = kooch_core::memory::return_freed();
        tracing::info!(target: "kooch_ecs::scene", ?took, "scene change: memory returned");
    }
}

/// Whether a copy of `scene` is open. A request still queued this frame is not counted.
pub fn scene_open(resources: &Resources, scene: Guid) -> bool {
    let (Some(path), Some(manager)) = (path_of(resources, scene), resources.get::<SceneManager>())
    else {
        return false;
    };
    manager
        .scenes()
        .iter()
        .any(|open| open.path.as_deref() == Some(path.as_path()))
}

/// The scene's file. The asset Guid is the `.meta`'s, not the document's own `id`.
fn path_of(resources: &Resources, scene: Guid) -> Option<std::path::PathBuf> {
    resources
        .get::<AssetDatabase>()?
        .entry(scene)
        .map(|entry| entry.path.clone())
}

/// True when it released a scene.
fn apply(manager: &mut SceneManager, request: SceneRequest, resources: &mut Resources) -> bool {
    let (SceneRequest::Load(scene) | SceneRequest::Add(scene) | SceneRequest::Close(scene)) =
        request;
    let Some(path) = path_of(resources, scene) else {
        tracing::error!(target: "kooch_ecs::scene", %scene, "scene change: not a known asset");
        return false;
    };
    let result = match request {
        SceneRequest::Close(_) => {
            let open: Vec<Guid> = manager
                .scenes()
                .iter()
                .filter(|open| open.path.as_deref() == Some(path.as_path()))
                .map(|open| open.id)
                .collect();
            for id in &open {
                manager.close(*id, resources);
            }
            return !open.is_empty();
        }
        SceneRequest::Add(_) => manager.open_additive(&path, resources).map(|_| ()),
        SceneRequest::Load(_) => manager.load(&path, resources),
    };
    match result {
        Ok(()) => {
            tracing::info!(target: "kooch_ecs::scene", path = %path.display(), "scene change");
            matches!(request, SceneRequest::Load(_))
        }
        Err(err) => {
            tracing::error!(
                target: "kooch_ecs::scene",
                path = %path.display(),
                "scene change failed: {err}"
            );
            false
        }
    }
}
