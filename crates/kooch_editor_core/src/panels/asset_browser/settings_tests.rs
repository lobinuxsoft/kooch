//! Where a dropped file lands.

use super::*;

/// 🔴 A dropped file used to land in whatever folder was selected — or in the project root when none
/// was, beside `Cargo.toml`, where nothing registers it and no build carries it.
#[test]
fn imports_always_land_under_assets() {
    let proj = Path::new("/proj");
    let assets = proj.join("assets");

    // Nothing selected: not the project root any more.
    assert_eq!(import_destination(None, Some(proj)), Some(assets.clone()));
    // Selected somewhere that is not assets: still assets.
    assert_eq!(
        import_destination(Some(&proj.join("src")), Some(proj)),
        Some(assets.clone()),
    );
    assert_eq!(
        import_destination(Some(proj), Some(proj)),
        Some(assets.clone())
    );
    // Selected inside assets: that folder, so dropping into a subfolder
    // still works.
    let props = assets.join("props");
    assert_eq!(import_destination(Some(&props), Some(proj)), Some(props));
}

/// No project, nowhere to import: the engine's tree is read-only.
#[test]
fn no_project_means_no_import() {
    assert_eq!(import_destination(Some(Path::new("/x")), None), None);
}
