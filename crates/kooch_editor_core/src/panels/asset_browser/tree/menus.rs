//! Right-click menus for folders and files. Writable roots only — the
//! engine's shipped assets are read-only from here.

use std::path::Path;

use crate::actions::{EditorAction, NewFileKind};
use crate::icons;

use super::model::{CreateKind, FileLeaf, FolderNode, FolderRole, PendingCreate, RenameState};

pub(in crate::panels) fn folder_menu(
    ui: &mut egui::Ui,
    node: &FolderNode,
    writable: bool,
    actions: &mut Vec<EditorAction>,
    rename: &mut Option<RenameState>,
    pending: &mut Option<PendingCreate>,
    data_types: &[String],
    role: FolderRole,
) {
    // Offered on folders too, and on read-only ones: opening the crate that owns a folder is how
    // you get at the code behind it, which is the whole point of the entry. The handler resolves
    // the workspace, so this works the same on a project folder and an engine one.
    if ui.button("Open in IDE").clicked() {
        actions.push(EditorAction::OpenInIde {
            file: node.path.clone(),
        });
        ui.close();
    }
    if !writable {
        if ui.button("Reveal in file manager").clicked() {
            actions.push(EditorAction::RevealInFileManager {
                path: node.path.clone(),
            });
            ui.close();
        }
        return;
    }
    // "New X" starts an inline name prompt rather than creating straight
    // away, so the typed name lands in the file name and the template.
    let mut start = |kind: CreateKind| {
        *pending = Some(PendingCreate {
            parent: node.path.clone(),
            kind,
            buffer: String::new(),
            focused: false,
        });
    };
    if ui
        .button(format!("{} New Folder", icons::FOLDER_PLUS))
        .clicked()
    {
        start(CreateKind::Folder);
        ui.close();
    }

    // 🔴 Every entry below is disabled outside the tree that would register it. The editor scans
    // `assets/` for assets and `src/` for scripts, so a file created anywhere else is a file
    // nothing reads — no error, no GUID, no compile, just a file.
    let entry = |ui: &mut egui::Ui, label: String, wants: FolderRole| {
        let refusal = role.refusal(wants);
        let resp = ui.add_enabled(refusal.is_none(), egui::Button::new(label));
        match refusal {
            Some(why) => {
                resp.on_disabled_hover_text(why);
                false
            }
            None => resp.clicked(),
        }
    };

    if entry(
        ui,
        format!("{} New Material", icons::FADERS),
        FolderRole::Assets,
    ) {
        start(CreateKind::Material);
        ui.close();
    }
    // 🔴 The graph first, and by name: a project's shaders are authored as nodes, so nobody has to
    // learn WGSL to make one. The hand-written entry below stays for the cases a graph cannot reach.
    if entry(
        ui,
        format!("{} New Shader Graph", icons::TREE_STRUCTURE),
        FolderRole::Assets,
    ) {
        start(CreateKind::File(NewFileKind::ShaderGraph));
        ui.close();
    }
    if entry(
        ui,
        format!("{} New Subgraph", icons::TREE_STRUCTURE),
        FolderRole::Assets,
    ) {
        start(CreateKind::File(NewFileKind::Subgraph));
        ui.close();
    }
    if entry(
        ui,
        format!("{} New Shader (WGSL)", icons::FADERS),
        FolderRole::Assets,
    ) {
        start(CreateKind::File(NewFileKind::Shader));
        ui.close();
    }
    // Scripts are code and go under `src/`; a scene and an input map are assets and go under
    // `assets/`.
    ui.menu_button(format!("{} New Script", icons::PLUS), |ui| {
        for (label, kind) in [
            (
                "Component (Rust)",
                CreateKind::File(NewFileKind::RustComponent),
            ),
            ("System (Rust)", CreateKind::File(NewFileKind::RustSystem)),
        ] {
            if entry(ui, label.to_owned(), FolderRole::Source) {
                start(kind);
                ui.close();
            }
        }
    });
    if entry(
        ui,
        format!("{} New Scene", icons::GLOBE),
        FolderRole::Assets,
    ) {
        start(CreateKind::File(NewFileKind::Scene));
        ui.close();
    }
    if entry(
        ui,
        format!("{} New Input Action", icons::GAME_CONTROLLER),
        FolderRole::Assets,
    ) {
        start(CreateKind::File(NewFileKind::InputAction));
        ui.close();
    }
    // Several per project, unlike settings: "Windows release" and
    // "Linux debug" are two presets rather than one with a switch, which
    // is the whole reason Godot's export presets are a list.
    if entry(
        ui,
        format!("{} New Build Preset", icons::PACKAGE),
        FolderRole::Assets,
    ) {
        start(CreateKind::File(NewFileKind::BuildPreset));
        ui.close();
    }
    // One per target (handheld, desktop, …); Set as Active Render Settings picks the applied one.
    if entry(
        ui,
        format!("{} New Render Settings", icons::FADERS),
        FolderRole::Assets,
    ) {
        start(CreateKind::File(NewFileKind::RenderSettings));
        ui.close();
    }
    if entry(
        ui,
        format!("{} New Texture Array", icons::STACK),
        FolderRole::Assets,
    ) {
        start(CreateKind::File(NewFileKind::TextureArray));
        ui.close();
    }
    // Not gated on there being one already: a second table is caught where it is read, with a line
    // naming the file that won, rather than by a disabled button nobody can explain.
    if entry(
        ui,
        format!("{} New Layers", icons::STACK),
        FolderRole::Assets,
    ) {
        start(CreateKind::File(NewFileKind::Layers));
        ui.close();
    }
    for (index, name) in data_types.iter().enumerate() {
        if entry(
            ui,
            format!("{} New {name}", icons::SLIDERS),
            FolderRole::Assets,
        ) {
            start(CreateKind::Data(index));
            ui.close();
        }
    }
    // The synthetic root node has an empty name; it is not itself
    // renamable / deletable (that would target the crate root).
    if !node.name.is_empty() {
        ui.separator();
        if ui.button("Rename").clicked() {
            *rename = Some(RenameState {
                path: node.path.clone(),
                buffer: node.name.clone(),
                focused: false,
            });
            ui.close();
        }
        if ui.button(format!("{} Delete", icons::TRASH)).clicked() {
            actions.push(EditorAction::DeleteFolder {
                path: node.path.clone(),
            });
            ui.close();
        }
    }
    ui.separator();
    if ui.button("Reveal in file manager").clicked() {
        actions.push(EditorAction::RevealInFileManager {
            path: node.path.clone(),
        });
        ui.close();
    }
}

pub(in crate::panels) fn leaf_menu(
    ui: &mut egui::Ui,
    leaf: &FileLeaf,
    writable: bool,
    _root: &Path,
    actions: &mut Vec<EditorAction>,
    rename: &mut Option<RenameState>,
    is_main: bool,
) {
    ui.set_min_width(240.0);
    // Opening comes first: it is what a scene is FOR, and it was the one thing this menu could not
    // do. Reaching a scene meant File > Open Scene and navigating to the file already under the
    // pointer.
    if is_scene(&leaf.path) {
        if ui
            .button(format!("{} Open Scene", icons::FOLDER_OPEN))
            .on_hover_text("Replace what is open with this scene")
            .clicked()
        {
            actions.push(EditorAction::OpenScene {
                path: Some(leaf.path.clone()),
            });
            ui.close();
        }
        if ui
            .button(format!("{} Open Additive", icons::PLUS))
            .on_hover_text("Open this scene beside the ones already open")
            .clicked()
        {
            actions.push(EditorAction::OpenSceneAdditive {
                path: Some(leaf.path.clone()),
            });
            ui.close();
        }
        ui.separator();
    }
    if offers_main_scene(&leaf.path, writable) {
        // Offered as disabled rather than hidden on the scene that already is the main one: a menu
        // that changes shape depending on a state nothing else displays is how you end up
        // right-clicking three scenes to find out which is which.
        let entry = egui::Button::new(format!("{} Set as Main Scene", icons::GLOBE));
        let resp = ui.add_enabled(!is_main, entry);
        if is_main {
            resp.on_disabled_hover_text("Already the scene this project opens with");
        } else if resp.clicked() {
            actions.push(EditorAction::SetMainScene {
                path: leaf.path.clone(),
            });
            ui.close();
        }
        ui.separator();
    }
    if let Some(guid) = active_settings_target(leaf, writable) {
        let entry = egui::Button::new(format!("{} Set as Active Render Settings", icons::FADERS));
        let resp = ui.add_enabled(!is_main, entry);
        if is_main {
            resp.on_disabled_hover_text("Already the settings this project and its game apply");
        } else if resp
            .on_hover_text("The editor and the game apply this file's settings from now on")
            .clicked()
        {
            actions.push(EditorAction::SetActiveRenderSettings { guid });
            ui.close();
        }
        ui.separator();
    }
    // Prefabs only. A scene is the same format but not the same invariant: it may have any number
    // of roots, and instancing needs exactly one. Offering this on a scene meant a four-root scene
    // failed at the click instead of never being offered — see `project::PREFAB_EXTENSION`.
    if leaf
        .path
        .extension()
        .is_some_and(|ext| ext == crate::project::PREFAB_EXTENSION)
        && ui
            .button(format!("{} Instantiate into Scene", icons::PACKAGE))
            .clicked()
    {
        // Only a *registered* prefab can be instanced: the guid is what both the local spawn and
        // the wire call address it by. An unregistered file has no identity yet, and the menu says
        // nothing rather than offering an action that would fail.
        if let Some((guid, _)) = &leaf.asset {
            actions.push(EditorAction::InstantiatePrefab {
                prefab: *guid,
                at: crate::viewport_pick::DropPoint::Authored,
            });
        }
        ui.close();
    }
    // Registered shaders only: the material names the shader by its guid.
    if let Some((guid, _)) = &leaf.asset
        && is_shader(&leaf.path)
        && !crate::shader_graph::subgraph::is_subgraph(&leaf.path)
        && writable
        && ui
            .button(format!("{} Create Material", icons::FADERS))
            .on_hover_text("A new material beside this shader, shading with it")
            .clicked()
    {
        if let (Some(folder), Some(name)) = (leaf.path.parent(), leaf.path.file_stem()) {
            actions.push(EditorAction::CreateMaterial {
                folder: folder.to_path_buf(),
                name: name.to_string_lossy().into_owned(),
                shader: Some(*guid),
            });
        }
        ui.close();
    }
    if ui.button("Open in IDE").clicked() {
        actions.push(EditorAction::OpenInIde {
            file: leaf.path.clone(),
        });
        ui.close();
    }
    if writable {
        ui.separator();
        if ui.button("Rename").clicked() {
            // Edit the name before the first extension; the suffix
            // (`.material`, `.rs`, `.block`, …) is re-attached on
            // commit.
            let stem = leaf.name.split('.').next().unwrap_or(&leaf.name).to_owned();
            *rename = Some(RenameState {
                path: leaf.path.clone(),
                buffer: stem,
                focused: false,
            });
            ui.close();
        }
        if ui.button(format!("{} Duplicate", icons::COPY)).clicked() {
            actions.push(EditorAction::DuplicateAsset {
                path: leaf.path.clone(),
            });
            ui.close();
        }
        if ui.button(format!("{} Delete", icons::TRASH)).clicked() {
            actions.push(EditorAction::DeleteAsset {
                path: leaf.path.clone(),
            });
            ui.close();
        }
        // Rust sources can be (re)registered as components / systems by
        // rescanning src/ — the editor detects which they are.
        if leaf.name.ends_with(".rs")
            && ui
                .button(format!("{} Register scripts", icons::PLUS))
                .clicked()
        {
            actions.push(EditorAction::RegisterScripts);
            ui.close();
        }
    }
    if let Some((guid, _)) = &leaf.asset {
        ui.separator();
        if ui.button("Copy GUID").clicked() {
            ui.ctx().copy_text(guid.to_string());
            ui.close();
        }
    }
    ui.separator();
    if ui.button("Reveal in file manager").clicked() {
        actions.push(EditorAction::RevealInFileManager {
            path: leaf.path.clone(),
        });
        ui.close();
    }
}

/// The guid "Set as Active Render Settings" would name, when it belongs on this file's menu (#2193).
fn active_settings_target(leaf: &FileLeaf, writable: bool) -> Option<kooch_core::Guid> {
    let settings = std::any::type_name::<kooch_render::settings::RenderSettings>();
    leaf.asset
        .as_ref()
        .filter(|(_, type_name)| writable && type_name == settings)
        .map(|(guid, _)| *guid)
}

/// Whether "Set as Main Scene" belongs on this file's menu (#808).
pub(super) fn offers_main_scene(path: &Path, writable: bool) -> bool {
    writable && is_scene(path)
}

/// Whether this file loads as a shader.
pub(super) fn is_shader(path: &Path) -> bool {
    path.extension().is_some_and(|ext| {
        kooch_render::material::SHADER_EXTENSIONS
            .iter()
            .any(|e| ext == *e)
    })
}

/// Whether this file is a scene rather than a prefab.
pub(super) fn is_scene(path: &Path) -> bool {
    path.extension()
        .is_some_and(|ext| ext == crate::project::SCENE_EXTENSION)
}

/// What a double-click on `path` does.
pub(in crate::panels) fn open_action(path: &Path) -> EditorAction {
    // An asset the editor can edit opens in the editor; everything
    // else goes to the IDE. Sending a `.inputmap` to a text editor
    // was technically an answer and never the one anyone wanted.
    let is_input_map = path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case(kooch_input::actions::INPUT_ACTION_EXTENSION));
    // 🔴 A scene opens the scene. It used to go to the IDE as text, which is a true answer to
    // "what is this file" and never the one anybody double-clicking a level was asking.
    if is_shader(path) {
        // A generated shader opens in the graph; a hand-written one goes to the IDE.
        EditorAction::OpenShaderGraph {
            path: path.to_path_buf(),
        }
    } else if path
        .extension()
        .is_some_and(|e| e == kooch_ui::source::UI_EXTENSION)
    {
        EditorAction::OpenUiBuilder {
            path: path.to_path_buf(),
        }
    } else if is_scene(path) {
        EditorAction::OpenScene {
            path: Some(path.to_path_buf()),
        }
    } else if is_input_map {
        EditorAction::OpenInputMap {
            path: path.to_path_buf(),
        }
    } else if crate::image_view::is_image(path) {
        EditorAction::OpenImageView {
            path: path.to_path_buf(),
        }
    } else {
        EditorAction::OpenInIde {
            file: path.to_path_buf(),
        }
    }
}

#[cfg(test)]
mod main_scene_entry_tests;
