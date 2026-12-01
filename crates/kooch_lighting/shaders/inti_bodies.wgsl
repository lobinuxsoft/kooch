// Band 2 of ADR 0004 (#2027): the bodies' solid cores between a point and the sun. What no shadow
// page holds: the night side, the exact terminator, an eclipse. Each core sits under its lowest
// relief, so it never shades twice what the pages already do.

// The share of the sun's disc, angular radius `a`, that a body's disc, angular radius `b`, leaves in
// view with their centres `delta` apart: the overlap of two uniform discs. After the exact model of
// CosmoScout VR's `eclipseShadows.glsl` (MIT; Schneegans et al., CGF 2022), clamped where rounding
// would take `acos` and `sqrt` out of their domain.
fn inti_disc_visible(a: f32, b: f32, delta: f32) -> f32 {
    if (delta >= a + b) {
        return 1.0;
    }
    // The body covers the whole sun.
    if (delta <= b - a) {
        return 0.0;
    }
    // The whole body in front of a larger sun: an annulus.
    if (delta <= a - b) {
        return 1.0 - (b * b) / (a * a);
    }
    let d1 = (a * a - b * b + delta * delta) / (2.0 * delta);
    let d2 = delta - d1;
    let covered = a * a * acos(clamp(d1 / a, -1.0, 1.0)) - d1 * sqrt(max(a * a - d1 * d1, 0.0))
        + b * b * acos(clamp(d2 / b, -1.0, 1.0)) - d2 * sqrt(max(b * b - d2 * d2, 0.0));
    return 1.0 - clamp(covered / (INTI_PI * a * a), 0.0, 1.0);
}

// How much of the sun, towards `to_light`, the bodies leave in view from `p`; the darkest one wins,
// as the issue's `min(vsm, bodies)` does with the pages.
fn inti_bodies(p: vec3<f32>, to_light: vec3<f32>) -> f32 {
    // The same disc the pages soften by, so both bands meet at one penumbra.
    let a = atan(max(inti.sun_softness, 1e-4));
    var visible = 1.0;
    for (var i = 0u; i < min(inti.body_count, {{INTI_MAX_BODIES}}u); i++) {
        let body = inti.bodies[i];
        let toward = body.xyz - p;
        let d = length(toward);
        // Inside a core is under every ground: the pages' to answer.
        if (!(d > body.w)) {
            continue;
        }
        let b = asin(body.w / d);
        // The chord form: `acos` of a dot loses a small angle to cancellation.
        let delta = 2.0 * asin(clamp(0.5 * length(to_light - toward / d), 0.0, 1.0));
        visible = min(visible, inti_disc_visible(a, b, delta));
    }
    return visible;
}
