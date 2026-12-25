//! The runtime's pipelines (#2076). Each keeps the bindings naga says its entry point reads, so
//! its bind group is built from one table of resources and no list is kept by hand.

/// One entry point's pipeline and the bindings it reads.
pub(crate) struct Pass {
    pub name: &'static str,
    pub pipeline: wgpu::ComputePipeline,
    pub bindings: Vec<u32>,
}

/// Every entry of `source` the runtime runs, compiled with `constants`.
pub(crate) fn compile(
    device: &wgpu::Device,
    cache: Option<&wgpu::PipelineCache>,
    label: &str,
    source: &str,
    entries: &[&'static str],
    constants: &[(&str, f64)],
) -> Result<Vec<Pass>, String> {
    let module = naga::front::wgsl::parse_str(source).map_err(|e| e.emit_to_string(source))?;
    let info = naga::valid::Validator::new(
        naga::valid::ValidationFlags::all(),
        naga::valid::Capabilities::all(),
    )
    .validate(&module)
    .map_err(|e| e.emit_to_string(source))?;
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some(label),
        source: wgpu::ShaderSource::Wgsl(source.into()),
    });
    let storage = device.limits().max_storage_buffers_per_shader_stage;
    entries
        .iter()
        .map(|&name| {
            let index = module
                .entry_points
                .iter()
                .position(|e| e.name == name)
                .ok_or_else(|| format!("{label} has no {name}"))?;
            let used = info.get_entry_point(index);
            let mut bindings = Vec::new();
            let mut buffers = 0;
            for (handle, var) in module.global_variables.iter() {
                let Some(binding) = &var.binding else {
                    continue;
                };
                if used[handle].is_empty() {
                    continue;
                }
                bindings.push(binding.binding);
                buffers += u32::from(matches!(var.space, naga::AddressSpace::Storage { .. }));
            }
            if buffers > storage {
                return Err(format!(
                    "{name} reads {buffers} storage buffers, the device binds {storage}"
                ));
            }
            bindings.sort_unstable();
            let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some(name),
                layout: None,
                module: &shader,
                entry_point: Some(name),
                compilation_options: wgpu::PipelineCompilationOptions {
                    constants,
                    ..Default::default()
                },
                cache,
            });
            Ok(Pass {
                name,
                pipeline,
                bindings,
            })
        })
        .collect()
}

/// `pass`'s bind group, each binding from `resource`.
pub(crate) fn group<'a>(
    device: &wgpu::Device,
    pass: &Pass,
    resource: impl Fn(u32) -> Option<wgpu::BindingResource<'a>>,
) -> Result<wgpu::BindGroup, String> {
    let entries = pass
        .bindings
        .iter()
        .map(|&binding| {
            let resource = resource(binding)
                .ok_or_else(|| format!("{} reads binding {binding}", pass.name))?;
            Ok(wgpu::BindGroupEntry { binding, resource })
        })
        .collect::<Result<Vec<_>, String>>()?;
    Ok(device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some(pass.name),
        layout: &pass.pipeline.get_bind_group_layout(0),
        entries: &entries,
    }))
}
