//! The frame's dispatches (#2076), the same list every frame: what runs is decided on the GPU by
//! the indirect args the control steps open and close, so the CPU never reads where it stands.

use super::groups::Groups;
use super::layout::{
    A_ABORT, A_ABORT_JOBS, A_ALLOC, A_COMMIT, A_COUNT, A_ENTER, A_FREE, A_GEN, A_JOBS, A_NEAR,
    A_PLAN, A_TILE, A_TOUCH, A_WRITE, F_EDIT, F_PLACE, F_REPUBLISH, Frame,
};
use super::passes::Pass;
use super::run::Source;
use kooch_core::gpu::count::CountedCompute as _;

/// Every runtime entry point, in the order `Step` names them.
pub(crate) const STEPS: [&str; 28] = [
    "settle_main",
    "mark_main",
    "census_main",
    "begin_main",
    "abort_main",
    "abort_jobs_main",
    "step_main",
    "plan_main",
    "plan_end_main",
    "touch_main",
    "prepare_main",
    "enter_main",
    "jobs_main",
    "gen_step_main",
    "count_step_main",
    "learn_step_main",
    "alloc_main",
    "write_step_main",
    "tile_step_main",
    "commit_step_main",
    "hold_main",
    "free_main",
    "commit_main",
    "near_main",
    "place_main",
    "republish_main",
    "finish_main",
    "stats_main",
];

#[derive(Clone, Copy)]
enum Step {
    Settle,
    Mark,
    Census,
    Begin,
    Abort,
    AbortJobs,
    Seed,
    Plan,
    PlanEnd,
    Touch,
    Prepare,
    Enter,
    Jobs,
    OpenGen,
    OpenCount,
    OpenAlloc,
    Alloc,
    OpenWrite,
    OpenTile,
    OpenCommit,
    Hold,
    Free,
    Commit,
    Near,
    Place,
    Republish,
    Finish,
    Stats,
}

enum Run {
    /// One thread: a control step.
    Once,
    /// Over `n` items, 64 to a workgroup.
    Over(u32),
    /// From an args slot the GPU wrote.
    From(u64),
}

/// The passes sorted into `STEPS`' order; an error names an entry point no module has.
pub(crate) fn sorted(mut passes: Vec<Pass>) -> Result<Vec<Pass>, String> {
    let rank = |name: &str| STEPS.iter().position(|s| *s == name);
    if let Some(stray) = passes.iter().find(|p| rank(p.name).is_none()) {
        return Err(format!("{} is not a runtime step", stray.name));
    }
    passes.sort_by_key(|p| rank(p.name));
    match passes.len() == STEPS.len() {
        true => Ok(passes),
        false => Err(format!(
            "the runtime has {} of {} steps",
            passes.len(),
            STEPS.len()
        )),
    }
}

/// What a frame records with.
pub(crate) struct Recording<'a> {
    pub passes: &'a [Pass],
    pub groups: &'a Groups,
    pub args: &'a wgpu::Buffer,
    pub census: &'a wgpu::Buffer,
    pub sources: &'a [Source],
    pub count: &'a Pass,
    pub write: &'a Pass,
    pub frame: &'a Frame,
}

fn dispatch(pass: &mut wgpu::ComputePass, args: &wgpu::Buffer, run: Run) {
    match run {
        Run::Once => pass.dispatch_counted(1, 1, 1),
        Run::Over(n) => {
            let groups = n.div_ceil(64);
            if groups > 0 {
                let x = groups.min(65535);
                pass.dispatch_counted(x, groups.div_ceil(x), 1);
            }
        }
        Run::From(slot) => pass.dispatch_indirect_counted(args, slot * 16),
    }
}

/// Records the whole frame into one compute pass; wgpu orders each dispatch after the last.
pub(crate) fn record(encoder: &mut wgpu::CommandEncoder, r: &Recording) {
    let Some(count) = r.groups.count.as_ref() else {
        return;
    };
    let Some(write) = r.groups.write.as_ref() else {
        return;
    };
    let f = r.frame;
    encoder.clear_buffer(r.census, 0, None);
    let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
        label: Some("kooch_terrain::runtime"),
        timestamp_writes: None,
    });
    let step = |pass: &mut wgpu::ComputePass, step: Step, run: Run| {
        let at = step as usize;
        let (Some(p), Some(group)) = (r.passes.get(at), r.groups.runtime.get(at)) else {
            return;
        };
        pass.set_pipeline(&p.pipeline);
        pass.set_bind_group(0, group, &[]);
        dispatch(pass, r.args, run);
    };
    step(&mut pass, Step::Settle, Run::Over(f.rows));
    if f.flags & F_EDIT != 0 {
        step(&mut pass, Step::Mark, Run::Over(f.nodes));
    }
    step(&mut pass, Step::Census, Run::Over(f.nodes));
    step(&mut pass, Step::Begin, Run::Once);
    step(&mut pass, Step::Abort, Run::From(A_ABORT));
    step(&mut pass, Step::AbortJobs, Run::From(A_ABORT_JOBS));
    // Top-down, one level a dispatch: a child plans after its parent decided.
    for _ in 0..=f.max_root {
        step(&mut pass, Step::Seed, Run::Once);
        step(&mut pass, Step::Plan, Run::From(A_PLAN));
    }
    step(&mut pass, Step::PlanEnd, Run::Once);
    step(&mut pass, Step::Touch, Run::From(A_TOUCH));
    step(&mut pass, Step::Prepare, Run::Once);
    step(&mut pass, Step::Enter, Run::From(A_ENTER));
    step(&mut pass, Step::Jobs, Run::From(A_JOBS));
    step(&mut pass, Step::OpenGen, Run::Once);
    for ((source, group), k) in r.sources.iter().zip(&r.groups.generate).zip(0u64..) {
        pass.set_pipeline(source.generate.pipeline());
        pass.set_bind_group(0, group, &[]);
        dispatch(&mut pass, r.args, Run::From(A_GEN + k));
    }
    step(&mut pass, Step::OpenCount, Run::Once);
    pass.set_pipeline(&r.count.pipeline);
    pass.set_bind_group(0, count, &[]);
    dispatch(&mut pass, r.args, Run::From(A_COUNT));
    step(&mut pass, Step::OpenAlloc, Run::Once);
    step(&mut pass, Step::Alloc, Run::From(A_ALLOC));
    step(&mut pass, Step::OpenWrite, Run::Once);
    pass.set_pipeline(&r.write.pipeline);
    pass.set_bind_group(0, write, &[]);
    dispatch(&mut pass, r.args, Run::From(A_WRITE));
    // Each generator over the same chunk: it skips the meshes of another's planets.
    let paint = |pass: &mut wgpu::ComputePass, what: usize, args: u64| {
        for (source, groups) in r.sources.iter().zip(&r.groups.paint) {
            pass.set_pipeline(&source.paint[what].pipeline);
            pass.set_bind_group(0, &groups[what], &[]);
            dispatch(pass, r.args, Run::From(args));
        }
    };
    paint(&mut pass, 0, A_WRITE);
    step(&mut pass, Step::OpenTile, Run::Once);
    paint(&mut pass, 1, A_TILE);
    step(&mut pass, Step::OpenCommit, Run::Once);
    step(&mut pass, Step::Hold, Run::From(A_FREE));
    step(&mut pass, Step::Free, Run::From(A_FREE));
    step(&mut pass, Step::Commit, Run::From(A_COMMIT));
    step(&mut pass, Step::Near, Run::From(A_NEAR));
    let rows = f.draws.min(f.rows / 2);
    if f.flags & F_PLACE != 0 {
        step(&mut pass, Step::Place, Run::Over(rows));
    }
    if f.flags & F_REPUBLISH != 0 {
        step(&mut pass, Step::Republish, Run::Over(rows));
    }
    step(&mut pass, Step::Finish, Run::Once);
    step(&mut pass, Step::Stats, Run::Once);
}
