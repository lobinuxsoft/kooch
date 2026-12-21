use super::*;

#[test]
fn slot_count_invariant() {
    // The state machine assumes a slot is always free while another is in flight.
    assert!(SLOT_COUNT >= 2, "ring must have at least 2 slots");
}

#[test]
fn readback_size_matches_cull_counts() {
    // The cull shader writes 4 atomic u32; drain_ready copies exactly N words.
    assert_eq!(
        MeshletStageCounters::BYTES as usize,
        std::mem::size_of::<CullStageCounts>()
    );
}
