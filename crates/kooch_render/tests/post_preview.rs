//! GPU integration test: the Shader Graph's post-process preview draws the effect over its test
//! image (#1201).

mod common;

use common::try_acquire_device;
use glam::Mat4;
use kooch_core::Guid;
use kooch_core::asset_database::{AssetDatabase, AssetEntry};
use kooch_core::asset_loader::AssetServer;
use kooch_core::assets::Assets;
use kooch_core::resource::Resources;
use kooch_ecs::archetype_registry::ArchetypeRegistry;
use kooch_ecs::component::registry::ComponentRegistry;
use kooch_ecs::mesh_renderer::MeshRenderer;
use kooch_ecs::query::AccessTracker;
use kooch_ecs::{Entity, EntityAllocator};
use kooch_render::material::{
    MATERIAL_TYPE_NAME, Material, MaterialLoader, MaterialParams, MaterialPipeline, MaterialPool,
    MaterialTexturePool, ParamValue, Shader, TextureRef,
};
use kooch_render::meshlet::Submitted;
use kooch_render::post_process::{PostPreview, PreviewMaterials};
use kooch_render::texture::{
    Image, ImageLoader, TEXTURE_ARRAY_TYPE_NAME, TextureArray, TextureArrayLoader,
};

const SIDE: u32 = 64;
const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

/// Renders `source` through the preview and returns the target's pixels.
fn preview(source: &str) -> Option<Vec<u8>> {
    let (device, queue) = try_acquire_device()?;
    let shader = Shader::parse(source).unwrap();
    let textures = MaterialTexturePool::new(&device, &queue);
    Some(draw(&device, &queue, &shader, &textures, &[]))
}

/// Renders `shader` with `slots` out of `textures` and returns the target's pixels.
fn draw(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    shader: &Shader,
    textures: &MaterialTexturePool,
    slots: &[TextureRef],
) -> Vec<u8> {
    let pool = MaterialPool::new(device, &[MaterialParams::default()]);
    let target = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("post_preview_target"),
        size: wgpu::Extent3d {
            width: SIDE,
            height: SIDE,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: FORMAT,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let view = target.create_view(&Default::default());
    let mut post = PostPreview::new(device, queue, FORMAT);
    let mut encoder = device.create_command_encoder(&Default::default());
    post.render(
        device,
        queue,
        &mut encoder,
        &view,
        (SIDE, SIDE),
        &shader.params_wgsl(),
        &shader.source,
        PreviewMaterials {
            pool: &pool,
            textures,
            slots,
        },
        0.0,
    )
    .unwrap();

    let readback = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("post_preview_readback"),
        size: (SIDE * SIDE * 4) as u64,
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    encoder.copy_texture_to_buffer(
        target.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &readback,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(SIDE * 4),
                rows_per_image: Some(SIDE),
            },
        },
        wgpu::Extent3d {
            width: SIDE,
            height: SIDE,
            depth_or_array_layers: 1,
        },
    );
    queue.submit(Some(encoder.finish()));
    readback.slice(..).map_async(wgpu::MapMode::Read, |_| {});
    let _ = device.poll(wgpu::PollType::Wait {
        submission_index: None,
        timeout: None,
    });
    readback
        .slice(..)
        .get_mapped_range()
        .expect("mapped buffer")
        .to_vec()
}

/// An identity effect shows the test image: red at the top-left, where the hue sweep starts.
#[test]
fn the_test_image_shows_through() {
    let source = "// kind: post_process\nfn post_process(input: SurfaceInput) -> vec4<f32> {\n    return sample_scene(input.uv);\n}";
    let Some(pixels) = preview(source) else {
        eprintln!("no GPU adapter; skipping");
        return;
    };
    let top_left = &pixels[0..4];
    assert!(
        top_left[0] > 200 && top_left[1] < 40 && top_left[2] < 40,
        "{top_left:?}"
    );
}

/// The effect is what is drawn, not the image under it.
#[test]
fn the_effect_is_applied() {
    let source = "// kind: post_process\nfn post_process(input: SurfaceInput) -> vec4<f32> {\n    return vec4<f32>(1.0) - sample_scene(input.uv);\n}";
    let Some(pixels) = preview(source) else {
        eprintln!("no GPU adapter; skipping");
        return;
    };
    let top_left = &pixels[0..4];
    assert!(
        top_left[0] < 40 && top_left[1] > 200 && top_left[2] > 200,
        "{top_left:?}"
    );
}

/// 🔴 Twelve textures and an array, read from files through the pipeline: the pixel is the array's
/// second layer, scaled to the first one's size, times the twelfth texture.
#[test]
fn a_material_samples_every_texture() {
    let Some((device, queue)) = try_acquire_device() else {
        eprintln!("no GPU adapter; skipping");
        return;
    };
    let dir = std::env::temp_dir().join(format!("kooch_texture_array_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut resources = Resources::new();
    let mut database = AssetDatabase::new();
    let mut add = |name: &str, type_name: &str| {
        let guid = Guid::new_v4();
        let path = dir.join(name);
        database.register(
            guid,
            AssetEntry {
                path: path.clone(),
                mtime: std::time::SystemTime::now(),
                type_name: Some(type_name.to_owned()),
            },
        );
        (path, guid)
    };
    let mut image = |name: &str, side: u32, rgba: [u8; 4]| {
        let (path, guid) = add(name, std::any::type_name::<Image>());
        image::RgbaImage::from_pixel(side, side, image::Rgba(rgba))
            .save(path)
            .unwrap();
        guid
    };
    let red = image("red.png", 8, [255, 0, 0, 255]);
    let green = image("green.png", 4, [0, 255, 0, 255]);
    let grey = image("grey.png", 4, [128, 128, 128, 255]);
    let (path, ground) = add("ground.texturearray", TEXTURE_ARRAY_TYPE_NAME);
    let array = TextureArray {
        layers: vec![Some(red), Some(green)],
    };
    std::fs::write(path, ron::to_string(&array).unwrap()).unwrap();

    let maps: String = (0..12)
        .map(|i| format!("var map_{i}: texture_2d<f32>;\n"))
        .collect();
    let source = format!(
        "// kind: post_process\n{maps}var ground: texture_2d_array<f32>;\n\
         fn post_process(input: SurfaceInput) -> vec4<f32> {{\n    \
         let layer = sample_surface_layer(ground, 1.0, input, input.uv, vec2<f32>(1.0));\n    \
         return layer * sample_surface(map_11, input, input.uv, vec2<f32>(1.0));\n}}"
    );
    let shader = Shader::parse(&source).unwrap();
    let shader_guid = Guid::new_v4();
    let mut material = Material {
        shader: Some(shader_guid),
        ..Default::default()
    };
    let mut assign = |name: &str, guid| {
        material
            .values
            .insert(name.to_owned(), ParamValue::Texture(Some(guid)))
    };
    assign("ground", ground);
    assign("map_11", grey);
    let (path, painted) = add("painted.material", MATERIAL_TYPE_NAME);
    std::fs::write(path, ron::to_string(&material).unwrap()).unwrap();

    let mut server = AssetServer::new();
    server.register_loader::<Material, _>(MaterialLoader);
    server.register_loader::<Image, _>(ImageLoader::linear());
    server.register_loader::<TextureArray, _>(TextureArrayLoader);
    let mut drawn = Submitted::default();
    drawn.set(
        (Entity::new(1, 0), 0),
        Mat4::IDENTITY,
        MeshRenderer {
            material: Some(painted),
            ..Default::default()
        },
    );
    // What the walk over the drawn entities reads; there are none.
    resources.insert(EntityAllocator::new());
    resources.insert(ComponentRegistry::new());
    resources.insert(ArchetypeRegistry::new());
    resources.insert(AccessTracker::new());
    resources.insert(server);
    resources.insert(database);
    resources.insert(drawn);
    resources.insert(Assets::<Material>::new());
    resources.insert(Assets::<Image>::new());
    resources.insert(Assets::<TextureArray>::new());

    let mut pipeline = MaterialPipeline::new(&device, &queue);
    pipeline.add_shader(shader_guid, &shader);
    pipeline.sync_from_resources(&device, &queue, &mut resources);
    let _ = std::fs::remove_dir_all(&dir);
    let slot = pipeline.lookup(painted).unwrap();
    let slots = pipeline.slot_texture_refs(slot);
    assert_eq!(slots.len(), 13);

    let pixels = draw(&device, &queue, &shader, pipeline.texture_pool(), &slots);
    let middle = ((SIDE / 2 * SIDE + SIDE / 2) * 4) as usize;
    let [r, g, b, _] = pixels[middle..middle + 4] else {
        unreachable!()
    };
    assert!(r < 5 && b < 5 && (120..=136).contains(&g), "{r} {g} {b}");
}
