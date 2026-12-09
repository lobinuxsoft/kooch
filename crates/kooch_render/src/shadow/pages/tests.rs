use super::*;

use super::pool::PoolConfig;

use kooch_lighting::ClusterSettings;

/// A camera looking down -Z from the origin, with the engine's own
/// projection so the census is exercised against the reversed infinite
/// frustum rather than a friendlier one.
fn camera(viewport: Vec2) -> CensusCamera {
    CensusCamera {
        world_from_view: Mat4::IDENTITY,
        clip_from_view: crate::projection::perspective_infinite_rh_reverse_z(
            60f32.to_radians(),
            viewport.x / viewport.y,
            0.1,
        ),
        viewport,
    }
}

fn grid(viewport: Vec2) -> ClusterGrid {
    ClusterGrid::new(&ClusterSettings::default(), viewport)
}

/// The frame a test censuses: this camera, these lights, no surface
/// filter — the walk over the frustum's whole volume.
fn frame<'a>(viewport: Vec2, lights: &'a [CensusLight]) -> CensusFrame<'a> {
    CensusFrame {
        camera: camera(viewport),
        lights,
        surfaces: &[],
    }
}

#[test]
fn a_chain_ends_at_one_page() {
    let config = PageConfig::default();
    assert_eq!(config.side(0), 128);
    assert_eq!(config.side(config.levels() - 1), 1);
}

#[test]
fn levels_cover_every_page() {
    let config = PageConfig::default();
    let counted: u32 = (0..config.levels()).map(|l| config.side(l).pow(2)).sum();
    assert_eq!(counted, config.face_pages());
    assert_eq!(config.level_base(0), 0);
    assert_eq!(config.level_base(1), config.side(0).pow(2));
}

#[test]
fn a_page_marks_once() {
    let mut out = PageCensus::new(PageConfig::default(), ClipmapConfig::default(), 2);
    assert!(out.mark(0, 0, 0, 3, 4));
    assert!(!out.mark(0, 0, 0, 3, 4));
    assert!(out.mark(1, 0, 0, 3, 4));
    assert!(out.mark(0, 1, 0, 3, 4));
    assert!(out.mark(0, 0, 1, 3, 4));
    assert_eq!(out.resident(), 4);
}

#[test]
fn a_distant_light_is_coarse() {
    let config = PageConfig::default();
    // Same screen-pixel footprint, one metre away against a hundred.
    let near = level_for(config, 1.0, 0.01);
    let far = level_for(config, 100.0, 0.01);
    assert!(near > far, "near {near} should be coarser than far {far}");
}

#[test]
fn an_unlit_frame_residents_nothing() {
    let viewport = Vec2::new(1280.0, 720.0);
    let out = census(
        PageConfig::default(),
        ClipmapConfig::default(),
        &grid(viewport),
        &frame(viewport, &[]),
    );
    assert_eq!(out.resident(), 0);
    assert_eq!(out.bytes(), 0);
}

#[test]
fn a_light_out_of_reach_is_skipped() {
    let viewport = Vec2::new(1280.0, 720.0);
    // Behind the camera, and a range that cannot cross the origin.
    let light = CensusLight::point(Vec3::new(0.0, 0.0, 500.0), 1.0);
    let out = census(
        PageConfig::default(),
        ClipmapConfig::default(),
        &grid(viewport),
        &frame(viewport, &[light]),
    );
    assert_eq!(out.pairs(), 0);
    assert_eq!(out.resident(), 0);
}

#[test]
fn residency_follows_the_screen() {
    let viewport = Vec2::new(1280.0, 720.0);
    let light = CensusLight::point(Vec3::new(0.0, 0.0, -10.0), 12.0);
    let out = census(
        PageConfig::default(),
        ClipmapConfig::default(),
        &grid(viewport),
        &frame(viewport, &[light]),
    );
    assert!(out.pairs() > 0, "the light reaches cells in front of it");
    assert!(out.resident() > 0, "and those cells need pages");
    // The whole point of the structure: what is resident is a fraction
    // of what the light could address.
    let addressable = PageConfig::default().face_pages() * CUBE_FACES as u32;
    assert!(
        out.resident() < addressable,
        "resident {} of {addressable} addressable",
        out.resident()
    );
}

#[test]
fn a_smaller_page_residents_more() {
    let viewport = Vec2::new(1280.0, 720.0);
    let light = CensusLight::point(Vec3::new(0.0, 0.0, -10.0), 12.0);
    let coarse = census(
        PageConfig {
            page: 256,
            virtual_size: 16384,
        },
        ClipmapConfig::default(),
        &grid(viewport),
        &frame(viewport, &[light]),
    );
    let fine = census(
        PageConfig {
            page: 64,
            virtual_size: 16384,
        },
        ClipmapConfig::default(),
        &grid(viewport),
        &frame(viewport, &[light]),
    );
    assert!(
        fine.resident() > coarse.resident(),
        "fine {} vs coarse {}",
        fine.resident(),
        coarse.resident()
    );
}

#[test]
fn a_spot_pays_one_face() {
    let viewport = Vec2::new(1280.0, 720.0);
    let at = Vec3::new(0.0, 0.0, -10.0);
    let point = census(
        PageConfig::default(),
        ClipmapConfig::default(),
        &grid(viewport),
        &frame(viewport, &[CensusLight::point(at, 12.0)]),
    );
    let spot = census(
        PageConfig::default(),
        ClipmapConfig::default(),
        &grid(viewport),
        &frame(viewport, &[CensusLight::spot(at, 12.0)]),
    );
    assert!(
        spot.resident() < point.resident(),
        "spot {} vs point {}",
        spot.resident(),
        point.resident()
    );
}

#[test]
fn a_sun_residents_a_fraction() {
    let viewport = Vec2::new(1280.0, 720.0);
    let config = PageConfig::default();
    let clipmap = ClipmapConfig::default();
    let out = census(
        config,
        clipmap,
        &grid(viewport),
        &frame(viewport, &[CensusLight::sun(Vec3::new(-0.3, -1.0, -0.2))]),
    );
    assert!(out.resident() > 0, "the sun reaches every cell");
    let addressable = clipmap.levels * config.side(0).pow(2);
    assert!(
        out.resident() < addressable,
        "resident {} of {addressable} addressable",
        out.resident()
    );
}

#[test]
fn a_coarse_level_holds_the_far_cells() {
    // Containment, not density, is what decides out there: no level
    // finer than the cell's own reach can hold it, whatever the screen
    // asked for.
    let clipmap = ClipmapConfig::default();
    assert_eq!(level_above(0.5), 0);
    assert_eq!(level_above(2.0), 1);
    assert_eq!(level_above(5.0), 3);
    assert_eq!(clipmap.extent(0), clipmap.base);
    assert_eq!(clipmap.extent(3), clipmap.base * 8.0);
}

#[test]
fn boxes_that_touch_overlap() {
    let a = WorldBox::new(Vec3::ZERO, Vec3::ONE);
    assert!(a.overlaps(&WorldBox::new(Vec3::splat(0.5), Vec3::splat(2.0))));
    assert!(
        a.overlaps(&WorldBox::new(Vec3::ONE, Vec3::splat(2.0))),
        "touching"
    );
    assert!(!a.overlaps(&WorldBox::new(Vec3::splat(1.01), Vec3::splat(2.0))));
    // Built from either corner, and it is the same box.
    assert_eq!(WorldBox::new(Vec3::ONE, Vec3::ZERO), a);
}

#[test]
fn a_surface_narrows_the_walk() {
    let viewport = Vec2::new(1280.0, 720.0);
    let lights = [CensusLight::point(Vec3::new(0.0, 0.0, -10.0), 12.0)];
    let whole = census(
        PageConfig::default(),
        ClipmapConfig::default(),
        &grid(viewport),
        &frame(viewport, &lights),
    );
    // One small box in front of the camera, where the light is.
    let surfaces = [WorldBox::new(Vec3::splat(-1.0), Vec3::new(1.0, 1.0, -9.0))];
    let narrowed = census(
        PageConfig::default(),
        ClipmapConfig::default(),
        &grid(viewport),
        &CensusFrame {
            camera: camera(viewport),
            lights: &lights,
            surfaces: &surfaces,
        },
    );
    assert!(
        narrowed.cells() < whole.cells(),
        "cells {} vs {}",
        narrowed.cells(),
        whole.cells()
    );
    assert!(
        narrowed.resident() < whole.resident(),
        "resident {} vs {}",
        narrowed.resident(),
        whole.resident()
    );
}

#[test]
fn a_surface_nothing_reaches_residents_nothing() {
    let viewport = Vec2::new(1280.0, 720.0);
    let lights = [CensusLight::point(Vec3::new(0.0, 0.0, -10.0), 12.0)];
    // Behind the camera, so no cell of the grid overlaps it.
    let surfaces = [WorldBox::new(Vec3::splat(400.0), Vec3::splat(401.0))];
    let out = census(
        PageConfig::default(),
        ClipmapConfig::default(),
        &grid(viewport),
        &CensusFrame {
            camera: camera(viewport),
            lights: &lights,
            surfaces: &surfaces,
        },
    );
    assert_eq!(out.cells(), 0);
    assert_eq!(out.resident(), 0);
}

#[test]
fn a_lamp_strides_two_thousand_pages() {
    // The floored local stride is what makes the flat table affordable: a full chain per lamp is
    // 131 070 pages and the chain from `local_floor` up is 2 046, rounded to a word boundary. If
    // this grows, the table below grows with it.
    let config = PageConfig::default();
    assert_eq!(config.local_face_pages(), 341);
    assert_eq!(super::mark::stride(config, ClipmapConfig::default()), 2048);
}

#[test]
fn the_flat_table_is_megabytes_not_108() {
    // The number that used to force the hash: 101 lights and a sun over FULL chains address 28 409
    // 856 pages — 108 MiB of `u32`, 42 % of the pool it would index.
    let config = PageConfig::default();
    let clipmap = ClipmapConfig::default();
    let slots = super::mark::padded_lights(101) + 1;
    let entries = super::mark::span(config, clipmap, slots);
    let bytes = entries * super::pool::PAGE_WIDEST as u64 * 4;
    // SIX words an entry: the slot, the frame last requested, the listing, the content generation,
    // the receivers' ask, and the frame the page was ALLOCATED.
    assert!(
        bytes < 14 * 1024 * 1024,
        "one view's table is {bytes} bytes"
    );
    let flat = 28_409_856u64 * 4;
    // ⚠️ EIGHT, and it used to be ten. The sixth word moved this from 10.5x under the flat answer
    // to 8.8x, so "an order of magnitude" has stopped being literally true.
    assert!(
        bytes * 8 < flat,
        "{bytes} bytes has stopped being a fraction of the full-chain flat answer's {flat}"
    );
}

#[test]
fn the_atlas_is_square_enough() {
    // A strip would pass `max_texture_dimension_2d` the moment a page is
    // wider than a handful of texels.
    let page = PageConfig::default();
    for pages in [64u32, 1000, 4096, 8192] {
        let config = PoolConfig {
            pages,
            views: 1,
            row_cap: u32::MAX,
        };
        let side = config.per_row() * page.page;
        assert!(side <= 16384, "{pages} pages want a {side}-texel atlas");
        assert!(
            config.per_row().pow(2) >= pages,
            "{} across does not hold {pages}",
            config.per_row()
        );
    }
}

/// The cascades stop being rasterised when the pages replace them.
#[test]
fn the_cascades_are_not_drawn_for_a_paged_sun() {
    let pass = include_str!("../pass.rs");
    let gate = pass
        .find("if prepared.draw_cascades {")
        .expect("`ShadowPass::record` no longer gates on the flag");
    let render = pass[gate..]
        .find("self.rasterizer.render(")
        .expect("the cascade raster left `record`; this test now guards nothing");
    // The spot and point draws follow and must NOT be inside the gate:
    // they share this atlas and have no page raster to replace them.
    let closes = pass[gate..]
        .find("\n        }\n")
        .expect("the gate never closes");
    assert!(
        render < closes,
        "the cascade raster is outside the gate it was supposed to be inside"
    );
    for other in ["render_points(", "render_spots("] {
        let at = pass[gate..]
            .find(other)
            .unwrap_or_else(|| panic!("`{other}` is gone from `record`"));
        assert!(
            at > closes,
            "`{other}` was pulled inside the cascade gate; the local lights \
             have no page raster yet and would stop casting"
        );
    }

    // 🔴 And the gate is its OWN flag. `cascades_enabled` means the sun's data in the frame uniform
    // is valid, and `IntiFrame::with_optional_shadows` turns `shadows_enabled` on when it is — a
    // flag `inti_shadow` checks BEFORE it branches to the pages.
    let frame = include_str!("../../meshlet/render_stage/frame/shadows.rs");
    assert!(
        frame.contains("let draw_cascades = cascades_enabled && !settings.virtual_pages;"),
        "the raster's gate stopped consulting `virtual_pages`"
    );
    assert!(
        frame.contains("let cascades_enabled = sun.is_some();"),
        "`cascades_enabled` is deciding something other than whether there is a sun; \
         `shadows_enabled` rides on it and turning it off turns the PAGES off too"
    );
}

/// The flag the raster's gate must not borrow.
#[test]
fn the_sampling_switch_is_not_the_drawing_switch() {
    let reader = concat!(
        include_str!("../../../../kooch_lighting/shaders/inti_pbr.wgsl"),
        include_str!("../../../../kooch_lighting/shaders/inti_pages.wgsl"),
        include_str!("../../../../kooch_lighting/shaders/inti_shade.wgsl"),
    );
    let branch = reader
        .find("inti_pages.sun.w > 0.5")
        .expect("the page branch is gone from `inti_shadow`");
    let guard = reader
        .find("inti.shadows_enabled == 0u")
        .expect("the master switch is gone from `inti_shadow`");
    assert!(
        guard < branch,
        "the page branch now runs before the `shadows_enabled` check; this test          guards an ordering that no longer exists"
    );

    // The one place that flag is set, and the condition it rides on.
    let frame = include_str!("../../../../kooch_lighting/src/frame.rs");
    assert!(
        frame.contains("let frame = if s.cascades_enabled {"),
        "`with_optional_shadows` no longer gates `with_shadows` on `cascades_enabled`;          the coupling this test exists for has moved"
    );
}

/// A lamp's pages are READ, and read without a cube slot.
#[test]
fn a_lamp_reads_its_pages_without_a_cube_slot() {
    let shading = concat!(
        include_str!("../../../../kooch_lighting/shaders/inti_pbr.wgsl"),
        include_str!("../../../../kooch_lighting/shaders/inti_pages.wgsl"),
        include_str!("../../../../kooch_lighting/shaders/inti_shade.wgsl"),
    );

    for kind in ["INTI_KIND_POINT", "INTI_KIND_SPOT"] {
        // `else if`, so this is the SHADOW branch and not the cone
        // falloff that tests the same discriminant earlier in the file.
        let at = shading
            .find(&format!("}} else if (light.kind == {kind}) {{"))
            .unwrap_or_else(|| panic!("the {kind} shadow branch is gone from the shading"));
        let branch = &shading[at..(at + 1400).min(shading.len())];
        assert!(
            branch.contains("inti_local_page_shadow("),
            "{kind} never reaches the page reader; its pages are drawn and never sampled"
        );
        // The page call must come BEFORE the slot test, or it inherits
        // the cube budget it exists to replace.
        let page = branch
            .find("inti_local_page_shadow(")
            .expect("checked above");
        let slot = branch
            .find("light.shadow_slot != INTI_NO_SHADOW_SLOT")
            .unwrap_or(usize::MAX);
        assert!(
            page < slot,
            "{kind} gates its page read on a cube slot; a lamp past the 32-cube budget \
             would stay fully lit with its own pages sitting drawn in the pool"
        );
    }

    // 🔴 And it biases like a LAMP. `INTI_POINT_DEPTH_BIAS` is four times `INTI_DEPTH_BIAS`, and the
    // doc beside those constants says why and what borrowing the sun's looks like: a stair-stepped
    // square printed on an empty floor under a lamp, the floor shadowing itself.
    let reader = shading
        .find("fn inti_local_page_shadow(")
        .expect("the page reader is gone");
    let end = shading[reader..]
        .find("\n}\n")
        .map(|e| reader + e)
        .unwrap_or(shading.len());
    // Comments stripped: this one NAMES the cascade constants to explain
    // why it does not use them, and a scan that reads prose finds what
    // the prose is warning about.
    let body: String = shading[reader..end]
        .lines()
        .filter(|line| !line.trim_start().starts_with("//"))
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        body.contains("INTI_POINT_DEPTH_BIAS") && body.contains("INTI_POINT_NORMAL_BIAS"),
        "the page reader biases with the sun's constants; a cube face is 90 degrees and \
         its texels are coarse, so a quarter of the depth push it needs prints the floor \
         on itself"
    );
    assert!(
        !body.contains("* INTI_DEPTH_BIAS") && !body.contains("* INTI_NORMAL_BIAS"),
        "the page reader still reaches for a cascade's bias somewhere"
    );

    // 🔴 And the reader agrees with the writer on depth, ALONG THE MAJOR AXIS. Two claims in one.
    let depth = concat!(
        include_str!("../../../shaders/page_depth.wgsl"),
        include_str!("../../../shaders/meshlet_terrain.wgsl"),
    );
    assert!(
        depth.contains("page_clip_w("),
        "the lamp draw stopped handing the rasteriser a w; its triangles are being \
         filled by linear interpolation between separately-divided corners"
    );
    // `depth * w` handed in as the constant PAGE_NEAR: the rasteriser's
    // own divide is what reconstructs `PAGE_NEAR / z` per fragment.
    assert!(
        depth.contains("            PAGE_NEAR,\n"),
        "the depth pass stopped handing PAGE_NEAR in as depth-times-w"
    );
    // 🔴 And it no longer rejects a vertex for landing on another face.
    assert!(
        !depth.contains("if face.z <= 1e-4"),
        "the lamp draw is rejecting vertices by face again; a seam-straddling triangle \
         gets one corner pushed out and the clipper fills in the rest"
    );
    assert!(
        shading.contains("PAGE_NEAR / max(major, PAGE_NEAR)"),
        "the reader stopped reconstructing depth the way the raster writes it"
    );
    assert!(
        !depth.contains("length(offset)") && !body.contains("PAGE_NEAR / max(length"),
        "a radial distance is back on one side of the comparison"
    );
}

/// a loss even when the count does not fall, because a lamp arrived in the same frame. Nothing else
/// in the page machine can tell — the sun's clipmap stamp hashes a *direction* and a departed sun
/// is handed `Vec3::NEG_Y`, which is a perfectly ordinary sun.
#[test]
fn a_lost_sun_is_a_loss() {
    let before = Casters {
        count: 1,
        sun: true,
    };
    let after = Casters {
        count: 1,
        sun: false,
    };
    assert!(after.lost(before));
}

#[test]
fn a_lost_lamp_is_a_loss() {
    let before = Casters {
        count: 4,
        sun: false,
    };
    let after = Casters {
        count: 3,
        sun: false,
    };
    assert!(after.lost(before));
}

/// A light arriving requests pages of its own and strands nobody
/// else's, so it must NOT void the table: that would be a full page
/// raster every time anything switched a lamp on.
#[test]
fn a_new_lamp_is_not() {
    let before = Casters {
        count: 1,
        sun: true,
    };
    let after = Casters {
        count: 2,
        sun: true,
    };
    assert!(!after.lost(before));
}

#[test]
fn a_scene_with_no_casters_is_empty() {
    assert!(Casters::default().is_empty());
    assert!(
        !Casters {
            count: 1,
            sun: false
        }
        .is_empty()
    );
}

// -- The device-fit cap (#1579) --------------------------------------------

/// 🔴 The table is one cell per addressable page, so the light count sets its size while residency
/// is bounded by the pool. Past the device's binding limit `create_buffer` hands back an INVALID
/// buffer and every submit after it fails with no cause named — four validation errors a frame,
/// for ever, with the shadows gone.
#[test]
fn the_table_fits_the_device() {
    let config = PageConfig::default();
    let clipmap = ClipmapConfig::default();
    let cell = u64::from(super::pool::PAGE_WIDEST) * 4;

    // The engine's own portable floor and up — see `TARGET_MAX_STORAGE_BUFFER_BINDING_SIZE`.
    for cap in [128u64 << 20, 256 << 20, 1 << 30] {
        for views in [1u32, 2, 8] {
            let slots = super::mark::slots_for_cap(cap, config, clipmap, views)
                .expect("the floor holds the sun");
            let bytes = super::mark::span(config, clipmap, slots) * u64::from(views) * cell;
            assert!(
                bytes <= cap,
                "cap {cap} / {views} views: {slots} slots want {bytes} bytes",
            );
        }
    }
}

/// 🔴 And a device too small for even the sun says so rather than asking for a buffer it knows is
/// too big. That request is what returns an INVALID buffer and makes every later submit fail with
/// no cause named.
///
/// The boundary is DERIVED, not written down: splitting the cell in #1579 halved it, and a
/// hardcoded cap silently stopped testing anything.
#[test]
fn a_sunless_cap_says_so() {
    let config = PageConfig::default();
    let clipmap = ClipmapConfig::default();
    let views = 8u32;
    let cell = u64::from(super::pool::PAGE_WIDEST) * 4;
    // What the sun's clipmap tail alone costs across every view.
    let sun =
        u64::from(clipmap.levels) * u64::from(config.side(0)).pow(2) * u64::from(views) * cell;

    assert_eq!(
        super::mark::slots_for_cap(sun - cell, config, clipmap, views),
        None,
        "one cell under the sun's own cost and it still asked",
    );
    assert!(
        super::mark::slots_for_cap(sun, config, clipmap, views).is_some(),
        "the sun exactly fits and it gave up",
    );
}

/// And it spends the room it has rather than giving up: one more slot would not fit.
#[test]
fn the_cap_is_not_wasteful() {
    let config = PageConfig::default();
    let clipmap = ClipmapConfig::default();
    let cell = u64::from(super::pool::PAGE_WIDEST) * 4;
    let cap = 128u64 << 20;

    let slots = super::mark::slots_for_cap(cap, config, clipmap, 2).expect("the floor fits");
    let over = super::mark::span(config, clipmap, slots + 1) * 2 * cell;

    assert!(slots > 2, "it capped to the sun alone");
    assert!(over > cap, "{} slots would still have fitted", slots + 1);
}

/// 🔴 The compaction walks one thread per entry, so its span and the TABLE's span have to be the
/// same number. Sized from the raw light count instead, it walked pages the table does not have —
/// and at 3 008 lights the dispatch was 82 176 workgroups against a 65 535 limit (#1579).
#[test]
fn the_dispatch_matches_the_table() {
    let config = PageConfig::default();
    let clipmap = ClipmapConfig::default();
    let cap = 128u64 << 20;

    for views in [1u32, 2, 8] {
        let room = super::mark::slots_for_cap(cap, config, clipmap, views).expect("the floor fits");
        for asked in [64u32, 2048, 3009, 100_000] {
            let slots = (super::mark::padded_lights(asked) + 1).min(room);
            let span = super::mark::span(config, clipmap, slots);
            assert!(
                slots <= room,
                "{asked} lights / {views} views walked {slots} slots against a table of {room}",
            );
            // And whatever the span, the dispatch folds inside one dimension.
            let (x, _) =
                kooch_core::gpu::tiled_workgroups(u32::try_from(span).unwrap_or(u32::MAX), 64);
            assert!(x <= kooch_core::gpu::MAX_WORKGROUPS_PER_DIM);
        }
    }
}

/// 🔴 A pass that walks a view's SPAN is dispatched over the light count, so past a few thousand
/// lights it crosses the 65 535 workgroups-per-dimension limit and every frame logs a validation
/// error with the shadows gone. The fold is `gid.y * (groups.x * GROUP) + gid.x`, which needs
/// `@builtin(num_workgroups)` — so requiring the builtin is how a missing fold is caught.
///
/// Three shipped without it before this test existed: `cs_compact`, the seat passes, then
/// `age_view`. Each one was found by a smoke test rather than here (#1579).
#[test]
fn every_span_pass_folds() {
    let sources = [
        (
            "page_mark_views",
            include_str!("../../../shaders/page_mark_views.wgsl"),
        ),
        (
            "page_mark_pool",
            include_str!("../../../shaders/page_mark_pool.wgsl"),
        ),
        (
            "page_compact",
            include_str!("../../../shaders/page_compact.wgsl"),
        ),
    ];
    // 🔴 BOUNDS itself on the span, not merely reads it. `cs_lod_offsets` reads `views.y` to
    // compute a base offset while being dispatched over the clipmap, and a test that cannot tell
    // the two apart fails on code that is correct.
    let walks_span = [">= view_span()", ">= raster.views.y"];

    for (name, source) in sources {
        for body in source.split("@compute").skip(1) {
            let entry = body
                .split_once("fn ")
                .and_then(|(_, rest)| rest.split_once('('))
                .map(|(entry, _)| entry.trim())
                .unwrap_or("?");
            // The entry point's own body, not the ones after it.
            let own = body.split("\n@compute").next().unwrap_or(body);
            let head = own.split_once(") {").map(|(head, _)| head).unwrap_or(own);
            if !walks_span.iter().any(|needle| own.contains(needle)) {
                continue;
            }
            assert!(
                head.contains("num_workgroups"),
                "{name}::{entry} walks the span without the 2-D fold, so it dies past 65 535 \
                 workgroups — see #1579",
            );
        }
    }
}
