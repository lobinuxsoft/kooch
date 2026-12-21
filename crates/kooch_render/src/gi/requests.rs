//! Who asked for the surfels' rays (#2176): `state`'s counters, read back a few frames late and
//! attached to the capture's `gi rays` scope, so a slow frame names its requester.

use super::SurfelPool;

/// Words of `state` in `gi_surfels.wgsl`, `STATE_WORDS` there.
pub(super) const STATE_WORDS: usize = 16;

impl SurfelPool {
    /// Copies this frame's counters into a free ring slot, mapped by [`Self::note_requests`] after
    /// the submit. Only while a capture can see them: otherwise the copy is GPU time for nobody.
    pub fn copy_requests(&mut self, encoder: &mut wgpu::CommandEncoder) {
        self.requests.drain_ready();
        self.pending = self.requests.acquire_slot();
        if let Some(slot) = self.pending {
            self.requests.write_copy(encoder, &self.state, 0, slot);
        }
    }

    /// Maps the slot copied this frame and notes the last counts read on `gi rays`.
    pub fn note_requests(&mut self, scopes: &kooch_core::gpu::GpuScopes) {
        if let Some(slot) = self.pending.take() {
            self.requests.submit_readback(slot);
        }
        let Some(c) = self.requests.last_frame_counts() else {
            return;
        };
        scopes.note(
            "gi rays",
            format!(
                "surfels={} spawned={} retired={} traced={} waited={} base={} boost={} \
                 newborn={} asleep={} denied={}",
                c[0], c[4], c[6], c[8], c[9], c[10], c[11], c[12], c[13], c[14],
            ),
        );
    }
}
