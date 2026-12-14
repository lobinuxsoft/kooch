
// The screen's rays (#2151): what leaves the screen reads the sky.
fn ray_light(origin: vec3<f32>, dir: vec3<f32>) -> vec3<f32> {
    return screen_trace(origin, dir).rgb;
}

// Where a ray ends, for the "GI rays" view: 1 on screen, 0 the sky.
fn ray_kind(origin: vec3<f32>, dir: vec3<f32>) -> u32 {
    return select(0u, 1u, screen_trace(origin, dir).w >= 0.0);
}
