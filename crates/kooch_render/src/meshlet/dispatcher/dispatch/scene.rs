use crate::meshlet::cull::CullParams;
use crate::meshlet::gpu_meshlet::GpuMeshletMesh;
use crate::meshlet::scene::{MeshletScene, SceneCullParams};
use kooch_core::gpu::count::CountedCompute as _;
use kooch_core::gpu::tiled_workgroups;

use super::super::MeshletCull;
use super::super::pipelines::MeshletCullPipelines;

impl MeshletCull {
    /// Scene-wide cull against a SINGLE [`GpuMeshletMesh`] (Phase 1.E.1).
    #[allow(clippy::too_many_arguments)]
    pub fn dispatch_scene(
        &self,
        pipelines: &MeshletCullPipelines,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        mesh: &GpuMeshletMesh,
        scene: &MeshletScene,
        cull_params: &CullParams,
        scene_params: &SceneCullParams,
    ) {
        let total_threads = scene_params.instance_count * scene_params.meshlets_per_mesh;
        debug_assert!(
            total_threads <= self.capacity,
            "scene total (instances × meshlets/mesh) {} exceeds dispatcher capacity {}",
            total_threads,
            self.capacity,
        );

        let params = self.stage_params(queue, cull_params);
        self.stage_scene(queue, scene_params);
        encoder.clear_buffer(&self.visible_count, 0, None);

        let cull_bg = self.build_cull_bg(pipelines, device, mesh);
        let scene_bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("meshlet_cull_scene_bg"),
            layout: &pipelines.scene_bgl,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: scene.instance_buffer().as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: self.scene_params_buffer.as_entire_binding(),
                },
            ],
        });

        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("meshlet_cull_scene_pass"),
                timestamp_writes: None,
            });
            pass.set_pipeline(&pipelines.pipeline_scene);
            pass.set_bind_group(0, &cull_bg, &[params]);
            pass.set_bind_group(2, &scene_bg, &[]);
            let (groups_x, groups_y) = tiled_workgroups(total_threads, 64);
            pass.dispatch_counted(groups_x, groups_y, 1);
        }

        self.mirror_count_to_indirect_args(encoder);
    }
}
