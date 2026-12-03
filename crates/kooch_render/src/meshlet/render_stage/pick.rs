//! Asking the primary view what it drew under a point (#2110): the editor's click on a planet's
//! ground, which has no CPU triangles to test.

use glam::Vec2;

use super::{MeshletRenderStage, ViewId};
use crate::meshlet::CursorPick;
use crate::meshlet::vbuf64_stage::Pick;

impl MeshletRenderStage {
    /// Asks the primary view's next frames what they draw at `at`, 0..1 across the view with y
    /// down; `None` stops asking. Only the R64 path answers.
    pub fn request_pick(&mut self, at: Option<Vec2>) {
        self.pick_at = at;
    }

    /// The newest answer, a few frames behind the request it names in [`CursorPick::at`].
    pub fn pick(&self) -> Option<CursorPick> {
        self.picked
    }

    /// Records the pass after the raster, when this view is the one being asked about.
    pub(super) fn record_pick(
        &mut self,
        view_id: ViewId,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
    ) {
        let Some(at) = self.pick_at.filter(|_| view_id == self.primary) else {
            return;
        };
        let view = &self.views[view_id];
        let Some(vbuf64) = view.vbuf64_stage.as_ref() else {
            return;
        };
        let rows = self.pipeline.region().map_or(0, |size| size.rows);
        let pick = self.pick.get_or_insert_with(|| Pick::new(device));
        vbuf64.record_pick(
            pick,
            device,
            queue,
            encoder,
            view.cull.visible_meshlets_buffer(),
            (at, rows),
        );
    }

    /// Takes home what earlier frames answered. After the submit.
    pub(super) fn poll_pick(&mut self) {
        if let Some(answer) = self.pick.as_mut().and_then(Pick::poll) {
            self.picked = Some(answer);
        }
    }
}
