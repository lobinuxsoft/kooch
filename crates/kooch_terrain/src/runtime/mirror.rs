//! CPU↔GPU mirrors compared scalar by scalar: a size check passes a `u32` the shader reads as an
//! `f32`, the same bits giving another number.

use naga::{ArraySize, Handle, Module, Scalar, ScalarKind, Type, TypeInner, VectorSize};

use super::shaders::{MODULES, STATS};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Int,
    Uint,
    Float,
}

const SOURCES: [&str; 5] = [
    include_str!("layout.rs"),
    include_str!("../generate.rs"),
    include_str!("../mesh.rs"),
    include_str!("../seam.rs"),
    include_str!("../stamp.rs"),
];

const CONSTS: [(&str, u32); 1] = [("PAGES", crate::mesh::PAGES as u32)];

fn kind(scalar: Scalar) -> Kind {
    assert_eq!(scalar.width, 4, "only 32-bit scalars are mirrored");
    match scalar.kind {
        ScalarKind::Sint => Kind::Int,
        ScalarKind::Uint => Kind::Uint,
        ScalarKind::Float => Kind::Float,
        other => panic!("unmirrored scalar {other:?}"),
    }
}

fn lanes(size: VectorSize) -> u32 {
    match size {
        VectorSize::Bi => 2,
        VectorSize::Tri => 3,
        VectorSize::Quad => 4,
    }
}

fn flatten(module: &Module, ty: Handle<Type>, at: u32, out: &mut Vec<(u32, Kind)>) {
    match &module.types[ty].inner {
        TypeInner::Scalar(s) | TypeInner::Atomic(s) => out.push((at, kind(*s))),
        TypeInner::Vector { size, scalar } => {
            out.extend((0..lanes(*size)).map(|i| (at + i * 4, kind(*scalar))));
        }
        TypeInner::Matrix {
            columns,
            rows,
            scalar,
        } => {
            let stride = if lanes(*rows) == 2 { 8 } else { 16 };
            for c in 0..lanes(*columns) {
                out.extend((0..lanes(*rows)).map(|r| (at + c * stride + r * 4, kind(*scalar))));
            }
        }
        TypeInner::Array {
            base,
            size: ArraySize::Constant(n),
            stride,
        } => {
            for i in 0..n.get() {
                flatten(module, *base, at + i * stride, out);
            }
        }
        TypeInner::Struct { members, .. } => {
            for m in members {
                flatten(module, m.ty, at + m.offset, out);
            }
        }
        other => panic!("unmirrored type {other:?}"),
    }
}

/// `name`'s scalars in WGSL, by byte offset.
fn wgsl(source: &str, name: &str) -> Vec<(u32, Kind)> {
    let module = naga::front::wgsl::parse_str(source).expect("parses");
    let (handle, _) = module
        .types
        .iter()
        .find(|(_, t)| t.name.as_deref() == Some(name))
        .unwrap_or_else(|| panic!("no WGSL struct {name}"));
    let mut out = Vec::new();
    flatten(&module, handle, 0, &mut out);
    out
}

/// The text between `head` and the line that closes it, in whichever source declares it.
fn declared(head: &str, end: &str) -> Option<String> {
    SOURCES.iter().find_map(|source| {
        let start = source.find(head)? + head.len();
        let rest = source.get(start..)?;
        Some(rest.get(..rest.find(end)?)?.to_string())
    })
}

fn count(n: &str) -> u32 {
    let n = n.trim().trim_end_matches("usize").replace('_', "");
    n.parse()
        .ok()
        .or_else(|| CONSTS.iter().find(|(c, _)| *c == n).map(|&(_, v)| v))
        .unwrap_or_else(|| panic!("unknown array length {n}"))
}

/// Appends `ty`'s scalars at `*at`, named `field`, moving `*at` past them.
fn push(ty: &str, field: &str, at: &mut u32, out: &mut Vec<(u32, Kind, String)>) {
    let ty = ty.trim();
    let scalar = match ty {
        "i32" => Some(Kind::Int),
        "u32" => Some(Kind::Uint),
        "f32" => Some(Kind::Float),
        _ => None,
    };
    if let Some(k) = scalar {
        out.push((*at, k, field.to_string()));
        *at += 4;
    } else if let Some(inner) = ty.strip_prefix('[').and_then(|t| t.strip_suffix(']')) {
        let (element, n) = inner.rsplit_once(';').expect("an array has a length");
        for _ in 0..count(n) {
            push(element, field, at, out);
        }
    } else {
        let name = ty.rsplit("::").next().unwrap_or(ty);
        if let Some(alias) = declared(&format!("type {name} = "), ";\n") {
            push(&alias, field, at, out);
        } else {
            for (_, k, inner) in rust(name) {
                out.push((*at, k, format!("{field}.{inner}")));
                *at += 4;
            }
        }
    }
}

/// `name`'s scalars as its Rust declaration lays them out (`repr(C)`, every field 4-byte).
fn rust(name: &str) -> Vec<(u32, Kind, String)> {
    let body = declared(&format!("struct {name} {{"), "\n}")
        .unwrap_or_else(|| panic!("no Rust struct {name}"));
    let mut out = Vec::new();
    let mut at = 0;
    for line in body.lines().map(str::trim) {
        if line.is_empty() || line.starts_with("//") || line.starts_with('#') {
            continue;
        }
        let line = line
            .trim_start_matches("pub(crate) ")
            .trim_start_matches("pub ");
        let (field, ty) = line.split_once(':').expect("a field has a type");
        push(ty.trim_end_matches(','), field.trim(), &mut at, &mut out);
    }
    out
}

/// Every WGSL scalar meets a Rust one of its kind at its offset; Rust's left over are padding.
fn same(source: &str, gpu: &str, cpu: &str) {
    let wgsl = wgsl(source, gpu);
    let rust = rust(cpu);
    for &(at, k) in &wgsl {
        let Some((_, mine, field)) = rust.iter().find(|(o, _, _)| *o == at) else {
            panic!("{cpu} has nothing at byte {at}, where {gpu} reads a {k:?}");
        };
        assert_eq!(
            *mine, k,
            "{cpu}.{field} at byte {at} is read by {gpu} as {k:?}"
        );
    }
    for (at, _, field) in &rust {
        let read = wgsl.iter().any(|(o, _)| o == at);
        let pad = field
            .rsplit('.')
            .next()
            .is_some_and(|f| f.starts_with("_pad"));
        assert!(
            read || pad,
            "{cpu}.{field} at byte {at} falls where {gpu} reads nothing"
        );
    }
}

/// A field whose type differs between the sides reads the right bytes as the wrong number.
#[test]
fn mirrors_agree_by_type() {
    let common = MODULES[1].source();
    for (gpu, cpu) in [
        ("Frame", "Frame"),
        ("Planet", "Planet"),
        ("Level", "Level"),
        ("ViewCell", "ViewCell"),
        ("Eye", "Eye"),
        ("Box", "StampBox"),
        ("GenJob", "Job"),
        ("CountJob", "CountJob"),
        ("WriteJob", "WriteJob"),
    ] {
        same(&common, gpu, cpu);
    }
    same(&STATS.source(), "Stats", "RuntimeStats");
    let generate =
        crate::generate::compose(crate::generate::BARE_SPHERE, glam::UVec3::new(32, 1, 1));
    same(&generate, "Stamp", "GpuStamp");
    let paint = crate::paint::source(crate::generate::BARE_SPHERE, glam::UVec3::new(32, 1, 1));
    same(&paint, "WriteJob", "WriteJob");
}
