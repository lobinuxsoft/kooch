// Where a block sits in the world (#2076): the cells from the world origin in integers, then its
// planet's turn. Mirrors `Placer::place` in draw/rows.rs. Needs `planets` and `levels`.

fn placed(p: u32, level: u32, cell: vec3<i32>) -> mat4x4<f32> {
    let planet = planets[p];
    let row = levels[p * LEVELS + level];
    let rel = vec3<f32>(cell - row.origin_cell) * row.side - row.origin_frac;
    let turn = mat3x3<f32>(planet.turn_x.xyz, planet.turn_y.xyz, planet.turn_z.xyz);
    return mat4x4<f32>(planet.turn_x, planet.turn_y, planet.turn_z, vec4<f32>(turn * rel, 1.0));
}
