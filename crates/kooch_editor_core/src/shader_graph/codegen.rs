//! Graph → `.shgraph`: the parameters it declares, one `let` per node, and the graph itself in the
//! block comment that rides above them (#1159).

use std::collections::{HashMap, HashSet};
use std::fmt::Write;

use egui_snarl::{InPinId, NodeId, OutPinId};

use super::{Graph, Node, OUTPUT_KINDS, embed};

mod emit;
mod function;
mod helpers;

use emit::Body;
pub(crate) use emit::widened;
use function::generate_function;
use helpers::helpers;

/// What saving `graph` writes at `path`: a function in a `.subgraph`, a shader anywhere else.
pub(crate) fn generate_file(graph: &Graph, path: &std::path::Path) -> Result<String, String> {
    match super::subgraph::is_subgraph(path) {
        true => generate_function(graph, &super::subgraph::function_of(path)),
        false => generate(graph),
    }
}

/// A `// use:` line per subgraph the graph calls, each file once.
fn use_lines(graph: &Graph) -> String {
    let paths: std::collections::BTreeSet<&str> = graph
        .node_ids()
        .filter_map(|(_, node)| match &node.node {
            Node::Subgraph { path, .. } | Node::Loop { path, .. } | Node::Function { path, .. } => {
                Some(path.as_str())
            }
            _ => None,
        })
        .collect();
    paths
        .iter()
        .map(|path| format!("// use: {path}\n"))
        .collect()
}

/// The whole `.shgraph` a graph generates: header, parameters, body and the graph itself.
pub(crate) fn generate(graph: &Graph) -> Result<String, String> {
    let (output, kind) = graph
        .node_ids()
        .find_map(|(id, node)| Some((id, node.output_kind()?.to_owned())))
        .ok_or("the graph has no Output node")?;
    if !OUTPUT_KINDS.contains(&kind.as_str()) {
        return Err(format!("a graph cannot generate a `{kind}` shader yet"));
    }
    for (_, node) in graph.node_ids() {
        if !node.fits(&kind) {
            return Err(format!(
                "{} does not exist in a {kind} shader",
                node.title()
            ));
        }
    }
    // An unlit transparent is both: the unlit body, blended by its alpha (#452).
    let unlit = kind == "unlit" || kind == "transparent_unlit";
    let post = kind == "post_process";
    let sky = kind == "sky";
    let ui = kind == "ui";
    let volume = kind == "volume";
    let planet = kind == "terrain" || volume;
    let transparent = kind == "transparent" || kind == "transparent_unlit";

    let wires: HashMap<InPinId, OutPinId> = graph.wires().map(|(from, to)| (to, from)).collect();
    let mut body = Body {
        graph,
        wires,
        names: HashMap::new(),
        visiting: HashSet::new(),
        lines: String::new(),
        next: 0,
        locals: 0,
        post,
        planet,
    };
    // What an unconnected output falls back to. 🔴 Not zero for the normal: `normalize` of it is
    // NaN, which naga refuses outright.
    let surface: &[&str] = &[
        "vec4<f32>(0.0)",
        "vec4<f32>(normalize(input.world_normal), 0.0)",
        "vec4<f32>(0.0)",
        "vec4<f32>(0.5)",
        "vec4<f32>(0.0)",
    ];
    // Alpha, then the clip it is tested against (#452).
    let fallbacks: Vec<&str> = if volume {
        vec!["vec4<f32>(length(input.position) - input.radius)"]
    } else if planet {
        vec!["vec4<f32>(input.altitude)"]
    } else if sky {
        vec!["vec4<f32>(0.0)"]
    } else if post {
        vec!["vec4<f32>(0.0)", "vec4<f32>(1.0)"]
    } else if ui {
        vec!["input.color", "vec4<f32>(1.0)"]
    } else if unlit {
        vec!["vec4<f32>(0.0)", "vec4<f32>(1.0)", "vec4<f32>(0.0)"]
    } else {
        [surface, &["vec4<f32>(1.0)", "vec4<f32>(0.0)"]].concat()
    };
    // Masked only when the clip is wired: an unwired clip would rasterise in the slower bin for
    // nothing.
    let clip = (!post && !ui && !sky && !planet)
        .then_some(fallbacks.len() - 1)
        .filter(|&input| body.wired_in(output, input));
    let outputs: Vec<String> = fallbacks
        .iter()
        .enumerate()
        .map(|(input, fallback)| body.input_or(output, input, fallback))
        .collect::<Result<_, _>>()?;

    let mut source = String::new();
    let _ = writeln!(source, "// kind: {kind}");
    if planet && !volume && plane_base(graph)? {
        let _ = writeln!(source, "// base: plane");
    }
    source.push_str(&use_lines(graph));
    let _ = writeln!(source, "{}", embed(graph)?);
    let _ = writeln!(
        source,
        "// Written by the shader graph. Edit it there: saving the graph replaces this file.\n"
    );
    source.push_str(&declarations(graph));
    source.push_str(&helpers(graph, planet));
    let (function, returns) = match (unlit, post) {
        _ if ui => ("ui", "vec4<f32>"),
        _ if volume => ("volume", "f32"),
        _ if planet => ("planet", "f32"),
        _ if sky => ("sky", "vec4<f32>"),
        (true, _) => ("unlit", "UnlitOutput"),
        (_, true) => ("post_process", "vec4<f32>"),
        _ => ("surface", "SurfaceOutput"),
    };
    let takes = match () {
        _ if ui => "UiInput",
        _ if planet => "PlanetInput",
        _ => "SurfaceInput",
    };
    let _ = writeln!(source, "fn {function}(input: {takes}) -> {returns} {{");
    if graph.node_ids().any(|(_, n)| n.declared().is_some()) {
        let _ = writeln!(source, "    let p = surface_params(input.material_id);");
    }
    source.push_str(&body.lines);
    if planet {
        // The material pass derives the slope from the distance, so the distance cannot read it.
        if source.contains("input.slope") || outputs[0].contains("input.slope") {
            return Err("Slope feeds only Layer nodes: it is measured on the distance".into());
        }
        let _ = writeln!(source, "    return {}.x;\n}}", outputs[0]);
        if volume {
            if let Some(flat) = with_engine_uses(&source) {
                kooch_terrain::validate_volume(&flat)?;
            }
            return finish(source);
        }
        source.push_str(&material(graph, body.wires)?);
        if let Some(flat) = with_engine_uses(&source) {
            kooch_terrain::validate_generator(&flat)?;
        }
        return finish(source);
    }
    if sky {
        // Opaque by definition: nothing is behind the sky to blend with.
        let _ = writeln!(source, "    return vec4<f32>({}.rgb, 1.0);\n}}", outputs[0]);
        return finish(source);
    }
    if post || ui {
        let _ = writeln!(
            source,
            "    return vec4<f32>({}.rgb, {}.x);\n}}",
            outputs[0], outputs[1]
        );
        return finish(source);
    }
    let _ = writeln!(source, "    var out: {returns};");
    if unlit {
        let _ = writeln!(source, "    out.color = {}.rgb;", outputs[0]);
        let _ = writeln!(source, "    out.alpha = {}.x;", outputs[1]);
    } else {
        let _ = writeln!(source, "    out.base_color = {}.rgb;", outputs[0]);
        let _ = writeln!(source, "    out.normal = normalize({}.xyz);", outputs[1]);
        let _ = writeln!(source, "    out.metallic = {}.x;", outputs[2]);
        let _ = writeln!(source, "    out.roughness = {}.x;", outputs[3]);
        let _ = writeln!(source, "    out.emissive = {}.rgb;", outputs[4]);
        if transparent || clip.is_some() {
            let _ = writeln!(source, "    out.alpha = {}.x;", outputs[5]);
        }
    }
    if let Some(input) = clip {
        let _ = writeln!(source, "    out.alpha_clip = {}.x;", outputs[input]);
    }
    let _ = writeln!(source, "    return out;\n}}");
    finish(source)
}

/// `source` with the engine files it uses appended, as the shader loader joins them; `None` when it
/// also uses a project file, which only the loader reads.
fn with_engine_uses(source: &str) -> Option<String> {
    let mut used = Vec::new();
    for line in source.lines().take_while(|line| line.starts_with("//")) {
        let Some(path) = line.strip_prefix("// use:").map(str::trim) else {
            continue;
        };
        let text = kooch_core::shader_uses::engine_source(path)?;
        used.push((std::path::PathBuf::from(path), text.to_owned()));
    }
    Some(kooch_core::shader_uses::flatten(source, &used))
}

/// `fn planet_material`: every Layer node's weight, in a body of its own (#1951). Two nodes of one
/// layer add up.
fn material(graph: &Graph, wires: HashMap<InPinId, OutPinId>) -> Result<String, String> {
    let layers: Vec<(NodeId, u32)> = graph
        .node_ids()
        .filter_map(|(id, cell)| match cell.node {
            Node::Layer(layer) => Some((id, layer)),
            _ => None,
        })
        .collect();
    let mut body = Body {
        graph,
        wires,
        names: HashMap::new(),
        visiting: HashSet::new(),
        lines: String::new(),
        next: 0,
        locals: 0,
        post: false,
        planet: true,
    };
    let count = kooch_terrain::LAYERS;
    let mut weights = vec![String::new(); count];
    // Without a Layer node the ground is layer 0, as it is for a hand-written generator.
    if layers.is_empty() {
        weights[0] = "1.0".to_owned();
    }
    for (id, layer) in layers {
        let slot = weights
            .get_mut(layer as usize)
            .ok_or_else(|| format!("Layer {layer} is past the last layer, {}", count - 1))?;
        let weight = body.input_or(id, 0, "vec4<f32>(0.0)")?;
        let term = format!("{weight}.x");
        *slot = if slot.is_empty() {
            term
        } else {
            format!("{slot} + {term}")
        };
    }
    let list: Vec<String> = weights
        .into_iter()
        .map(|w| if w.is_empty() { "0.0".to_owned() } else { w })
        .collect();
    let mut out = format!("\nfn planet_material(input: PlanetInput) -> array<f32, {count}> {{\n");
    out.push_str(&body.lines);
    let _ = writeln!(
        out,
        "    return array<f32, {count}>({});\n}}",
        list.join(", ")
    );
    Ok(out)
}

/// 🔴 The graph never writes a file the engine cannot read. A shader that fails to parse is written
/// all the same, fails to reload, and leaves every reader — the Inspector above all — showing the
/// parameters from before it, with nothing on screen saying why (#1159).
fn finish(source: String) -> Result<String, String> {
    match kooch_render::material::Shader::parse(&source) {
        Err(error) => Err(format!("{error}")),
        Ok(_) => Ok(source),
    }
}

/// `struct SurfaceParams`, `SURFACE_DEFAULTS` and the texture declarations the graph's nodes ask
/// for, in the order the nodes were added.
fn declarations(graph: &Graph) -> String {
    let mut out = String::new();
    let params: Vec<_> = graph
        .node_ids()
        .filter_map(|(_, node)| node.declared())
        .collect();
    if !params.is_empty() {
        out.push_str("struct SurfaceParams {\n");
        for param in &params {
            let hint = match param.hint.as_str() {
                "" => String::new(),
                hint => format!("  // {hint}"),
            };
            let _ = writeln!(out, "    {}: {},{hint}", param.name, wgsl_type(param.width));
        }
        out.push_str("}\n\nconst SURFACE_DEFAULTS = SurfaceParams(\n");
        for param in &params {
            let _ = writeln!(
                out,
                "    {},  // {}",
                literal(param.width, param.default),
                param.name
            );
        }
        out.push_str(");\n\n");
    }
    out.push_str(&textures(graph));
    out
}

/// A declaration per texture node, in the order they were added.
fn textures(graph: &Graph) -> String {
    let mut out = String::new();
    for (_, node) in graph.node_ids() {
        let (name, shape, fallback) = match &node.node {
            Node::Texture { name, fallback, .. } => (name, "texture_2d", fallback),
            Node::TextureArray { name, fallback } => (name, "texture_2d_array", fallback),
            _ => continue,
        };
        let _ = writeln!(out, "var {name}: {shape}<f32>;  // @default({fallback})");
    }
    if !out.is_empty() {
        out.push('\n');
    }
    out
}

/// A swizzle as WGSL, widened to four components. A pattern naming anything but `x`, `y`, `z` or `w`
/// is refused rather than written: the file would fail to parse with the graph's own name on it.
fn swizzled(value: &str, pattern: &str) -> Result<String, String> {
    let pattern = pattern.trim();
    if pattern.is_empty() || pattern.len() > 4 || !pattern.chars().all(|c| "xyzw".contains(c)) {
        return Err(format!("`{pattern}` is not a swizzle of x, y, z or w"));
    }
    Ok(match pattern.len() {
        1 => format!("vec4<f32>({value}.{pattern})"),
        2 => format!("vec4<f32>({value}.{pattern}, 0.0, 0.0)"),
        3 => format!("vec4<f32>({value}.{pattern}, 0.0)"),
        _ => format!("{value}.{pattern}"),
    })
}

/// Four numbers as a WGSL `vec4<f32>`, each written so it always reads as a float.
fn vec4_literal(value: [f32; 4]) -> String {
    let parts: Vec<String> = value.iter().map(|v| format!("{v:?}")).collect();
    format!("vec4<f32>({})", parts.join(", "))
}

fn wgsl_type(width: u32) -> &'static str {
    match width {
        1 => "f32",
        2 => "vec2<f32>",
        3 => "vec3<f32>",
        _ => "vec4<f32>",
    }
}

/// A member's starting value, as WGSL writes it.
fn literal(width: u32, value: [f32; 4]) -> String {
    let numbers: Vec<String> = value
        .iter()
        .take(width.max(1) as usize)
        .map(|v| format!("{v:?}"))
        .collect();
    match width {
        1 => numbers[0].clone(),
        _ => format!("{}({})", wgsl_type(width), numbers.join(", ")),
    }
}

/// Whether a terrain graph measures from a plane: one base node per graph, since the engine builds
/// the octree, the colliders and "up" around the one it names (#1950).
fn plane_base(graph: &Graph) -> Result<bool, String> {
    let has = |wanted: &Node| graph.node_ids().any(|(_, cell)| cell.node == *wanted);
    match (has(&Node::SphereBase), has(&Node::PlaneBase)) {
        (true, true) => {
            Err("a terrain graph holds one base node: Sphere Base or Plane Base".into())
        }
        (_, plane) => Ok(plane),
    }
}
