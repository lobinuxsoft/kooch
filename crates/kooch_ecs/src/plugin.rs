//! ECS plugin that registers the entity allocator and GPU sync system.

use kooch_core::app::App;
use kooch_core::plugin::Plugin;
use kooch_core::stage::Stage;

use crate::allocator::EntityAllocator;
use crate::archetype_registry::ArchetypeRegistry;
use crate::commands::{Commands, commands_apply_system};
use crate::component::ComponentNames;
use crate::component::component_despawn_cleanup_system;
use crate::component::registry::ComponentRegistry;
use crate::directional_light::DirectionalLight;
use crate::dynamic_components::DynamicComponents;
#[cfg(feature = "dynamic")]
use crate::entity::Entity;
use crate::ephemeral::EphemeralComponents;
use crate::hierarchy::{
    Children, GlobalTransform, Parent, hierarchy_sync_system, transform_propagation_system,
};
use crate::lod_force_level::LodForceLevel;
use crate::mesh_renderer::MeshRenderer;
use crate::name::Name;
use crate::orthographic_camera::OrthographicCamera;
use crate::persistent_id::{PersistentId, PersistentIdAllocator};
use crate::perspective_camera::PerspectiveCamera;
use crate::point_light::PointLight;
use crate::query::AccessTracker;
use crate::scene_manager::SceneManager;
use crate::sky_renderer::SkyRenderer;
use crate::spot_light::SpotLight;
use crate::transform::Transform;

/// Plugin that bootstraps the entity and component systems.
pub struct EcsPlugin;

/// Registers built-in engine components (Transform, Name).
fn register_builtin_components(resources: &mut kooch_core::resource::Resources) {
    if let Some(registry) = resources.get_mut::<ComponentRegistry>() {
        registry.register_cpu_reflected::<Transform>();
        registry.register_cpu_reflected::<Name>();
        registry.register_cpu_reflected::<crate::order::Order>();
        registry.register_cpu_reflected::<Parent>();
        registry.register_cpu_reflected::<crate::hierarchy::PositionOnly>();
        registry.register_cpu_reflected::<crate::hierarchy::GridCell>();
        registry.register_cpu_reflected::<crate::hierarchy::FloatingOrigin>();
        registry.register_cpu_reflected::<Children>();
        registry.register_cpu_reflected::<GlobalTransform>();
        registry.register_cpu_reflected::<PerspectiveCamera>();
        registry.register_cpu_reflected::<OrthographicCamera>();
        registry.register_cpu_reflected::<DirectionalLight>();
        registry.register_cpu_reflected::<PointLight>();
        registry.register_cpu_reflected::<SpotLight>();
        registry.register_cpu_reflected::<SkyRenderer>();
        registry.register_cpu_reflected::<crate::AtmosphereVolume>();
        registry.register_cpu_reflected::<MeshRenderer>();
        registry.register_cpu_reflected::<crate::spline::Spline>();
        registry.register_cpu_reflected::<crate::spline::placement::SplinePlacement>();
        registry.register_cpu_reflected::<crate::post_process::PostProcess>();
        registry.register_cpu_reflected::<crate::post_process_volume::PostProcessVolume>();
        // Ordinary scene data despite being an editor concept: the link
        // between an instance and its prefab has to survive closing the
        // editor, so it is written to the scene file like anything else.
        registry.register_cpu_reflected::<crate::prefab_instance::PrefabInstance>();
        registry.register_cpu_reflected::<crate::prefab_instance::PrefabMember>();
        registry.register_cpu_reflected::<LodForceLevel>();
        registry.register_cpu_reflected::<PersistentId>();
        // 🔴 Unconditional, and it used to be behind the `testing` feature.
        registry.register_cpu_reflected::<crate::testing::spin::Spin>();
    }
}

impl Plugin for EcsPlugin {
    fn build(&self, app: &mut App) {
        app.insert_resource(EntityAllocator::new());
        app.insert_resource(ComponentRegistry::new());
        app.insert_resource(ArchetypeRegistry::new());
        app.insert_resource(AccessTracker::new());
        app.insert_resource(Commands::new());
        app.insert_resource({
            let mut ephemeral = EphemeralComponents::new();
            // 🔴 What a spline laid down is described by the curve, not by the file. Without this
            // `adopt_unowned` gives every one of them the active scene on save, and the next load
            // brings them back beside a freshly laid run (#1467).
            ephemeral.insert(std::any::TypeId::of::<crate::spline::placement::Placed>());
            ephemeral
        });
        app.insert_resource(DynamicComponents::new());
        app.insert_resource(ComponentNames::new());
        app.insert_resource(PersistentIdAllocator::new());
        app.insert_resource(SceneManager::new());

        // Register built-in components before user startup systems.
        app.add_system(Stage::Startup, register_builtin_components);
        // The bus anything can fire a shake onto, and anything can listen to (#1419).
        app.add_event::<crate::impulse::Impulse>();

        // Order within a stage is insertion order — these MUST stay in this sequence. 1. Apply
        // deferred commands (spawn/despawn/insert/remove). 2. Clean up despawned entities from
        // component storages. Hierarchy sync and transform propagation run before GPU sync.
        app.add_system(Stage::Update, crate::testing::spin::spin_pivots);
        // Before PostUpdate's propagation, so a run laid down this frame has world transforms by
        // the time anything draws it.
        app.add_system(Stage::Update, crate::spline::placement::place_along_splines);
        // Before anything reads a mask: a legacy field the author cannot see must not outrank the
        // one they can (#1320).
        app.add_system(Stage::First, crate::mesh_renderer::migrate_renderer_layers);
        // 🔴 First of the frame, so everything after reads a recentred world; whatever caches a world
        // position orders itself after this and reads `OriginShift` (#51).
        app.insert_resource(crate::hierarchy::OriginShift::default());
        app.insert_resource(crate::hierarchy::WorldOrigin::default());
        // The cell a playing game publishes; a watching editor draws with it (#1972).
        app.add_system(
            Stage::Startup,
            |resources: &mut kooch_core::resource::Resources| {
                if !resources.contains::<crate::StreamedComponents>() {
                    resources.insert(crate::StreamedComponents::new());
                }
                if let Some(streamed) = resources.get_mut::<crate::StreamedComponents>() {
                    streamed.add::<crate::hierarchy::FloatingOrigin>();
                    streamed.add::<crate::hierarchy::GridCell>();
                }
            },
        );
        app.insert_resource(crate::hierarchy::OriginAnchor::default());
        app.add_system(Stage::First, crate::hierarchy::grid::rehome_cells);
        app.add_system(Stage::First, crate::hierarchy::grid::rebase_origin);
        // 🔴 Propagation runs TWICE, and both passes are load-bearing (#1316). This one resolves
        // the world the solver is about to read; the `PostUpdate` one below publishes what the
        // solver just wrote, so the frame draws the step it simulated instead of the previous one.
        // Avian and rapier's Bevy plugins split it the same way.
        app.add_system(Stage::PrePhysics, hierarchy_sync_system);
        app.add_system(Stage::PrePhysics, transform_propagation_system);
        app.add_system(Stage::PostUpdate, hierarchy_sync_system);
        app.add_system(Stage::PostUpdate, transform_propagation_system);
        // Last: a scene swapped mid-frame leaves the stage's other systems a half-built world.
        app.add_system(Stage::Last, crate::scene_manager::apply_scene_requests);

        app.add_system(Stage::GpuSync, commands_apply_system);
        app.add_system(Stage::GpuSync, component_despawn_cleanup_system);

        #[cfg(feature = "dynamic")]
        {
            use kooch_core::dynamic::{ComponentBridge, EntityBridge};
            use kooch_plugin_api::types::{pack_entity, unpack_entity};

            use crate::component::DynamicTypeRegistry;
            use crate::component::plugin_bridge::register_schema;

            app.insert_resource(DynamicTypeRegistry::new());

            // A plugin's component types have no TypeId here, so they
            // are registered by name into the registry the editor reads
            // beside the reflected one.
            app.insert_resource(ComponentBridge::new(|resources, schema| {
                let Some(registry) = resources.get_mut::<DynamicTypeRegistry>() else {
                    return Err(kooch_plugin_api::component::RegisterError::NoRegistry);
                };
                // Until a plugin can be asked which one it is, the type's
                // own path prefix identifies the source — enough to drop
                // its types together on unload.
                let source = schema
                    .type_name
                    .split("::")
                    .next()
                    .unwrap_or(&schema.type_name)
                    .to_owned();
                register_schema(registry, schema, &source)
            }));

            app.insert_resource(EntityBridge::new(
                |resources| {
                    let alloc = resources
                        .get_mut::<EntityAllocator>()
                        .expect("EntityAllocator not found");
                    let entity = alloc.spawn();
                    pack_entity(entity.index(), entity.generation())
                },
                |resources, handle| {
                    let alloc = resources
                        .get_mut::<EntityAllocator>()
                        .expect("EntityAllocator not found");
                    let (index, generation) = unpack_entity(handle);
                    alloc.despawn(Entity::new(index, generation))
                },
            ));
        }
    }

    fn name(&self) -> &str {
        "EcsPlugin"
    }
}

#[cfg(test)]
mod tests;
