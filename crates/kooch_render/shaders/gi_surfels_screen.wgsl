
// The screen's rays (#2151): what leaves the screen reads the sky.
fn ray_light(origin: vec3<f32>, dir: vec3<f32>) -> vec3<f32> {
    return screen_trace(origin, dir).rgb;
}
