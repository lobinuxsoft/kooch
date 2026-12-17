//! Draws and dispatches this process recorded, counted where they are recorded (#2174). The HUD's
//! old figure was a constant; `clippy.toml` bans the uncounted calls so a new pass cannot slip by.
#![allow(clippy::disallowed_methods)]

use std::ops::Range;
use std::sync::atomic::{AtomicU32, Ordering};

static DRAWS: AtomicU32 = AtomicU32::new(0);
static DISPATCHES: AtomicU32 = AtomicU32::new(0);

/// Draws and dispatches recorded since the last call, which starts the next count.
pub fn take() -> (u32, u32) {
    (
        DRAWS.swap(0, Ordering::Relaxed),
        DISPATCHES.swap(0, Ordering::Relaxed),
    )
}

fn drew() {
    DRAWS.fetch_add(1, Ordering::Relaxed);
}

fn dispatched() {
    DISPATCHES.fetch_add(1, Ordering::Relaxed);
}

/// `wgpu::ComputePass`'s dispatches, counted.
pub trait CountedCompute {
    fn dispatch_counted(&mut self, x: u32, y: u32, z: u32);
    fn dispatch_indirect_counted(&mut self, args: &wgpu::Buffer, offset: u64);
}

impl CountedCompute for wgpu::ComputePass<'_> {
    fn dispatch_counted(&mut self, x: u32, y: u32, z: u32) {
        dispatched();
        self.dispatch_workgroups(x, y, z);
    }

    fn dispatch_indirect_counted(&mut self, args: &wgpu::Buffer, offset: u64) {
        dispatched();
        self.dispatch_workgroups_indirect(args, offset);
    }
}

/// `wgpu::RenderPass`'s draws, counted. An indirect draw counts once: the GPU decides its size.
pub trait CountedRender {
    fn draw_counted(&mut self, vertices: Range<u32>, instances: Range<u32>);
    fn draw_indexed_counted(
        &mut self,
        indices: Range<u32>,
        base_vertex: i32,
        instances: Range<u32>,
    );
    fn draw_indirect_counted(&mut self, args: &wgpu::Buffer, offset: u64);
    fn draw_tasks_counted(&mut self, x: u32, y: u32, z: u32);
    fn draw_tasks_indirect_counted(&mut self, args: &wgpu::Buffer, offset: u64);
}

impl CountedRender for wgpu::RenderPass<'_> {
    fn draw_counted(&mut self, vertices: Range<u32>, instances: Range<u32>) {
        drew();
        self.draw(vertices, instances);
    }

    fn draw_indexed_counted(
        &mut self,
        indices: Range<u32>,
        base_vertex: i32,
        instances: Range<u32>,
    ) {
        drew();
        self.draw_indexed(indices, base_vertex, instances);
    }

    fn draw_indirect_counted(&mut self, args: &wgpu::Buffer, offset: u64) {
        drew();
        self.draw_indirect(args, offset);
    }

    fn draw_tasks_counted(&mut self, x: u32, y: u32, z: u32) {
        drew();
        self.draw_mesh_tasks(x, y, z);
    }

    fn draw_tasks_indirect_counted(&mut self, args: &wgpu::Buffer, offset: u64) {
        drew();
        self.draw_mesh_tasks_indirect(args, offset);
    }
}
