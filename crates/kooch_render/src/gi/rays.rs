//! The scene's acceleration structure for the surfels' hardware rays (#2152).

/// What the hardware rays need from the device: ray queries, and the hit triangle handed back for
/// its normal.
pub const RAY_FEATURES: wgpu::Features = wgpu::Features::EXPERIMENTAL_RAY_QUERY
    .union(wgpu::Features::EXPERIMENTAL_RAY_HIT_VERTEX_RETURN);

/// Whether `device` can trace the surfels' rays in hardware.
pub fn available(device: &wgpu::Device) -> bool {
    device.features().contains(RAY_FEATURES)
}

const FLAGS: wgpu::AccelerationStructureFlags = wgpu::AccelerationStructureFlags::PREFER_FAST_TRACE
    .union(wgpu::AccelerationStructureFlags::ALLOW_RAY_HIT_VERTEX_RETURN);

/// The top level the rays query, shared by every camera.
pub struct SceneRays {
    tlas: wgpu::Tlas,
    built: bool,
}

impl SceneRays {
    pub fn new(device: &wgpu::Device) -> Self {
        Self {
            tlas: device.create_tlas(&wgpu::CreateTlasDescriptor {
                label: Some("gi_scene_tlas"),
                max_instances: 1,
                flags: FLAGS,
                update_mode: wgpu::AccelerationStructureUpdateMode::Build,
            }),
            built: false,
        }
    }

    /// Builds what changed since the last frame; a query of a never-built structure is invalid.
    pub fn record(&mut self, encoder: &mut wgpu::CommandEncoder) {
        if !self.built {
            encoder.build_acceleration_structures(std::iter::empty(), [&self.tlas]);
            self.built = true;
        }
    }

    pub fn tlas(&self) -> &wgpu::Tlas {
        &self.tlas
    }
}
