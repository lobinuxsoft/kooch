//! Test code for `pool`, in its own file.

use super::*;

fn pool(pages: u32, views: u32) -> PoolConfig {
    PoolConfig {
        pages,
        views,
        row_cap: u32::MAX,
    }
}

/// 🔴 Views share one atlas: a second camera costs a page table, not a share of the pages (#2130).
#[test]
fn views_share_one_atlas() {
    let (one, two) = (pool(6144, 1), pool(6144, 2));
    assert_eq!(two.per_row(), one.per_row());
    assert_eq!(two.layers(), one.layers());
    assert_eq!(two.total(), one.total());
}

/// 🔴 The budget survives the cap. The clamp this replaces bought
/// 4096 of the 6144 asked for; the layers keep all of them.
#[test]
fn the_cap_multiplies_layers_not_lost_pages() {
    let capped = pool(6144, 1).fit_atlas(8192, 128);
    assert_eq!(capped.per_row(), 64, "a layer stops at the limit");
    assert_eq!(capped.per_row() * 128, 8192);
    assert_eq!(capped.slice(), 4096, "pages a layer holds");
    assert_eq!(capped.layers(), 2, "the atlas grew in depth");
    assert!(
        capped.total() >= 6144,
        "kept the budget: {}",
        capped.total()
    );
}

/// A pool that already fits gains nothing and loses nothing.
#[test]
fn a_pool_that_fits_stays_one_layer() {
    let small = pool(1024, 1).fit_atlas(8192, 128);
    assert_eq!(small.layers(), 1);
    assert_eq!(small.total(), small.slice());
}
