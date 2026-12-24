use super::*;
use crate::reflect::Reflect;

#[test]
fn default_values() {
    let r = MeshRenderer::default();
    assert!(r.mesh.is_none());
    assert!(r.material.is_none());
    assert!(r.visible);
    assert!(r.cast_shadows);
    assert!(r.receive_shadows);
}

#[test]
fn material_field_is_asset_ref_with_canonical_type() {
    use crate::reflect::FieldKind;
    let r = MeshRenderer::default();
    let mat_meta = r
        .reflect_fields()
        .iter()
        .find(|f| f.name == "material")
        .expect("material field reflected");
    assert_eq!(mat_meta.kind, FieldKind::AssetRef);
    assert_eq!(
        mat_meta.asset_type, "kooch_render::material::asset::Material",
        "attribute must equal `type_name::<Material>()` so the picker filter matches sidecar entries",
    );
}

#[test]
fn reflect_fields() {
    let r = MeshRenderer::default();
    let fields = r.reflect_fields();
    let names: Vec<&str> = fields.iter().map(|f| f.name).collect();
    // `mesh` is reflected as a typed AssetRef — the inspector
    // renders it via the asset-picker dropdown.
    assert_eq!(
        names,
        &[
            "mesh",
            "material",
            "visible",
            "cast_shadows",
            "receive_shadows",
            "emits_light",
            "layers",
            "layer"
        ],
    );
}

/// Regression: the `asset_type` string MUST match `std::any::type_name::<T>()` exactly, because the
/// asset server uses that as the sidecar's `asset_type` value and the inspector picker filters by
/// exact-match string. Re-exported paths (e.g.
#[test]
fn mesh_asset_type_matches_canonical_type_name() {
    let r = MeshRenderer::default();
    let mesh_meta = r
        .reflect_fields()
        .iter()
        .find(|f| f.name == "mesh")
        .expect("mesh field reflected");
    assert_eq!(
        mesh_meta.asset_type, "kooch_render::meshlet::asset::MeshletMesh",
        "attribute string must equal `type_name::<MeshletMesh>()` so the picker filter matches the AssetEntry's type_name",
    );
}

#[test]
fn mesh_field_is_asset_ref_with_meshlet_type() {
    use crate::reflect::FieldKind;
    let r = MeshRenderer::default();
    let mesh_meta = r
        .reflect_fields()
        .iter()
        .find(|f| f.name == "mesh")
        .expect("mesh field should be reflected");
    assert_eq!(mesh_meta.kind, FieldKind::AssetRef);
    assert_eq!(
        mesh_meta.asset_type,
        "kooch_render::meshlet::asset::MeshletMesh"
    );
}

#[test]
fn reflect_get_and_set_round_trip_guid() {
    use crate::reflect::{Reflect, ReflectValue};
    let mut r = MeshRenderer::default();
    let g = Guid::new_v4();

    // Set via reflection.
    r.reflect_set(
        "mesh",
        ReflectValue::AssetRef {
            guid: Some(g),
            asset_type: "kooch_render::meshlet::asset::MeshletMesh".to_owned(),
        },
    )
    .expect("set should succeed");
    assert_eq!(r.mesh, Some(g));

    // Get via reflection.
    let got = r.reflect_get("mesh").expect("get should succeed");
    assert_eq!(
        got,
        ReflectValue::AssetRef {
            guid: Some(g),
            asset_type: "kooch_render::meshlet::asset::MeshletMesh".to_owned(),
        },
    );
}

#[test]
fn mesh_field_round_trips_a_guid() {
    let g = Guid::new_v4();
    let r = MeshRenderer {
        mesh: Some(g),
        ..Default::default()
    };
    assert_eq!(r.mesh, Some(g));
}

/// 🔴 The Inspector draws a named checklist only for a field the metadata marks, and the names come
/// from the project's own table (#1218). Unmarked, the mask would be a number nobody can read.
#[test]
fn the_layers_are_the_project_s() {
    use crate::reflect::Reflect;
    let fields = MeshRenderer::default().reflect_fields();
    let mask = fields
        .iter()
        .find(|meta| meta.name == "layers")
        .expect("the renderer carries a mask");
    assert!(
        mask.layers,
        "the mask is not marked as the project's layers"
    );

    // 🔴 #1320: the single layer a #1307 scene names still loads, and stays out of the Inspector —
    // one question, one field an author can see.
    let legacy = fields
        .iter()
        .find(|meta| meta.name == "layer")
        .expect("the named layer still loads");
    assert!(legacy.hidden, "the legacy layer is still drawn");
}
