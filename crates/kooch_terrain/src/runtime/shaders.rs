//! The runtime's WGSL (#2076): each module is its entry file appended to the includes it reads.

const COMMON: &str = include_str!("../../shaders/runtime/common.wgsl");
const INT64: &str = include_str!("../../shaders/runtime/int64.wgsl");
const TREE: &str = include_str!("../../shaders/runtime/tree.wgsl");
const RULES: &str = include_str!("../../shaders/runtime/rules.wgsl");
const HEAP: &str = include_str!("../../shaders/runtime/heap.wgsl");
const ROWS: &str = include_str!("../../shaders/runtime/rows.wgsl");
const PLACEMENT: &str = include_str!("../../shaders/runtime/placement.wgsl");

/// One shader module and the entry points the runtime builds from it.
pub(crate) struct Module {
    pub name: &'static str,
    pub parts: &'static [&'static str],
    pub entries: &'static [&'static str],
}

impl Module {
    pub fn source(&self) -> String {
        self.parts.concat()
    }
}

pub(crate) const MARK: Module = Module {
    name: "terrain_mark",
    parts: &[
        COMMON,
        RULES,
        include_str!("../../shaders/runtime/mark.wgsl"),
    ],
    entries: &["mark_main"],
};

pub(crate) const CONTROL: Module = Module {
    name: "terrain_control",
    parts: &[
        COMMON,
        TREE,
        include_str!("../../shaders/runtime/control.wgsl"),
    ],
    entries: &[
        "begin_main",
        "census_main",
        "step_main",
        "plan_end_main",
        "prepare_main",
        "gen_step_main",
        "count_step_main",
        "learn_step_main",
        "write_step_main",
        "commit_step_main",
    ],
};

pub(crate) const PLAN: Module = Module {
    name: "terrain_plan",
    parts: &[
        COMMON,
        TREE,
        RULES,
        include_str!("../../shaders/runtime/plan.wgsl"),
    ],
    entries: &["plan_main"],
};

pub(crate) const TOUCH: Module = Module {
    name: "terrain_touch",
    parts: &[
        COMMON,
        TREE,
        include_str!("../../shaders/runtime/touch.wgsl"),
    ],
    entries: &["touch_main"],
};

pub(crate) const ENTER: Module = Module {
    name: "terrain_enter",
    parts: &[
        COMMON,
        INT64,
        include_str!("../../shaders/runtime/enter.wgsl"),
    ],
    entries: &["enter_main"],
};

pub(crate) const JOBS: Module = Module {
    name: "terrain_jobs",
    parts: &[
        COMMON,
        TREE,
        include_str!("../../shaders/runtime/jobs.wgsl"),
    ],
    entries: &["jobs_main"],
};

pub(crate) const ALLOC: Module = Module {
    name: "terrain_alloc",
    parts: &[
        COMMON,
        HEAP,
        include_str!("../../shaders/runtime/alloc.wgsl"),
    ],
    entries: &["alloc_main"],
};

pub(crate) const COMMIT: Module = Module {
    name: "terrain_commit",
    parts: &[
        COMMON,
        HEAP,
        ROWS,
        PLACEMENT,
        include_str!("../../shaders/runtime/commit.wgsl"),
    ],
    entries: &["hold_main", "free_main", "commit_main", "near_main"],
};

pub(crate) const ABORT: Module = Module {
    name: "terrain_abort",
    parts: &[
        COMMON,
        HEAP,
        include_str!("../../shaders/runtime/abort.wgsl"),
    ],
    entries: &["abort_main", "abort_jobs_main"],
};

pub(crate) const PLACE: Module = Module {
    name: "terrain_place",
    parts: &[
        COMMON,
        ROWS,
        PLACEMENT,
        include_str!("../../shaders/runtime/place.wgsl"),
    ],
    entries: &["settle_main", "place_main", "republish_main", "finish_main"],
};

pub(crate) const STATS: Module = Module {
    name: "terrain_stats",
    parts: &[COMMON, include_str!("../../shaders/runtime/stats.wgsl")],
    entries: &["stats_main"],
};

/// The GI field's fill (#2158): built by `FieldFill`, not by the runtime's pass table.
pub(crate) const FIELD: Module = Module {
    name: "terrain_field",
    parts: &[COMMON, include_str!("../../shaders/field_fill.wgsl")],
    entries: &["field_fill_main"],
};

/// The GI far layer's heights (#2153): reads the field fill's `planet_distance`.
pub(crate) const FAR: Module = Module {
    name: "terrain_far",
    parts: &[
        COMMON,
        include_str!("../../shaders/field_fill.wgsl"),
        include_str!("../../shaders/far_fill.wgsl"),
    ],
    entries: &["far_fill_main"],
};

pub(crate) const MODULES: [&Module; 11] = [
    &MARK, &CONTROL, &PLAN, &TOUCH, &ENTER, &JOBS, &ALLOC, &COMMIT, &ABORT, &PLACE, &STATS,
];

#[cfg(test)]
mod tests {
    use super::{FAR, FIELD, MODULES};

    /// Every module's errors at once: naga stops at a module's first one.
    #[test]
    fn every_module_validates() {
        let mut errors = Vec::new();
        for module in MODULES.into_iter().chain([&FIELD, &FAR]) {
            let source = module.source();
            let parsed = match naga::front::wgsl::parse_str(&source) {
                Ok(parsed) => parsed,
                Err(e) => {
                    errors.push(format!("{}: {}", module.name, e.emit_to_string(&source)));
                    continue;
                }
            };
            let mut validator = naga::valid::Validator::new(
                naga::valid::ValidationFlags::all(),
                naga::valid::Capabilities::all(),
            );
            if let Err(e) = validator.validate(&parsed) {
                errors.push(format!("{}: {}", module.name, e.emit_to_string(&source)));
            }
            for entry in module.entries {
                if !parsed.entry_points.iter().any(|e| e.name == *entry) {
                    errors.push(format!("{} has no {entry}", module.name));
                }
            }
        }
        assert!(errors.is_empty(), "{}", errors.join("\n"));
    }
}
