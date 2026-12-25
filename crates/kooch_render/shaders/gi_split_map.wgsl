// The finest probes' octahedral maps (#2202), side by side in a texture: the sampler blends the four
// texels around a normal.

const MAP_SIDE: i32 = 6;
// A map with a texel more on every side, for the filter to cross the octahedron's folds.
const MAP_BLOCK: u32 = 8u;
const MAP_COLUMNS: u32 = 256u;

// Light times its weight, then the weight, so what the filter blends is still a weighted mean.
@group(1) @binding(0) var maps: texture_2d<f32>;
@group(1) @binding(1) var maps_sampler: sampler;

fn map_corner(slot: u32) -> vec2<u32> {
    return vec2<u32>(slot % MAP_COLUMNS, slot / MAP_COLUMNS) * MAP_BLOCK;
}

// Where a normal falls in any probe's block, in texels.
fn map_place(normal: vec3<f32>) -> vec2<f32> {
    return octa_encode(normal) * f32(MAP_SIDE) + vec2<f32>(1.0);
}

fn map_light(slot: u32, place: vec2<f32>) -> vec4<f32> {
    let at = (vec2<f32>(map_corner(slot)) + place) / vec2<f32>(textureDimensions(maps));
    return textureSampleLevel(maps, maps_sampler, at, 0.0);
}
