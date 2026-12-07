//! How much video memory the device offers and how much is in use (#2114). wgpu has no public
//! reading (gfx-rs/wgpu#2447): it queries `VK_EXT_memory_budget` only for its own OOM thresholds,
//! and drops the extension on RADV, whose accounting drifts (gfx-rs/wgpu#9742).

/// Device memory in bytes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Vram {
    /// What the device offers: the whole heap from sysfs, this process's budget from Vulkan.
    pub total: u64,
    /// What is in use out of `total`.
    pub used: u64,
}

impl Vram {
    pub fn free(&self) -> u64 {
        self.total.saturating_sub(self.used)
    }
}

/// Reads the adapter's memory: amdgpu's sysfs first, which RADV leaves exact, then
/// `VK_EXT_memory_budget`. `None` when neither answers.
pub fn read(device: &wgpu::Device, info: &wgpu::AdapterInfo) -> Option<Vram> {
    sysfs(info).or_else(|| vulkan(device, info))
}

/// amdgpu's counters for the adapter's PCI slot. An integrated GPU also counts GTT, the system
/// memory it shares.
fn sysfs(info: &wgpu::AdapterInfo) -> Option<Vram> {
    if !cfg!(target_os = "linux") || info.device_pci_bus_id.is_empty() {
        return None;
    }
    let dir = std::path::Path::new("/sys/bus/pci/devices").join(&info.device_pci_bus_id);
    let field = |name: &str| -> Option<u64> {
        std::fs::read_to_string(dir.join(name))
            .ok()?
            .trim()
            .parse()
            .ok()
    };
    let mut vram = Vram {
        total: field("mem_info_vram_total")?,
        used: field("mem_info_vram_used")?,
    };
    if info.device_type == wgpu::DeviceType::IntegratedGpu {
        vram.total = vram.total.saturating_add(field("mem_info_gtt_total")?);
        vram.used = vram.used.saturating_add(field("mem_info_gtt_used")?);
    }
    Some(vram)
}

#[cfg(any(target_os = "linux", target_os = "windows"))]
#[allow(unsafe_code)]
fn vulkan(device: &wgpu::Device, info: &wgpu::AdapterInfo) -> Option<Vram> {
    use ash::vk;
    if info.backend != wgpu::Backend::Vulkan {
        return None;
    }
    // SAFETY: the HAL device is only read, and no wgpu call runs while it is held.
    let hal = unsafe { device.as_hal::<wgpu::hal::api::Vulkan>() }?;
    // wgpu enables the extension only where it trusts it; on RADV it is off and sysfs answered.
    if !hal
        .enabled_device_extensions()
        .contains(&ash::ext::memory_budget::NAME)
    {
        return None;
    }
    let mut budget = vk::PhysicalDeviceMemoryBudgetPropertiesEXT::default();
    let mut props = vk::PhysicalDeviceMemoryProperties2::default().push_next(&mut budget);
    // SAFETY: the physical device belongs to this instance, and the extension is enabled on it.
    unsafe {
        hal.shared_instance()
            .raw_instance()
            .get_physical_device_memory_properties2(hal.raw_physical_device(), &mut props);
    }
    let memory = props.memory_properties;
    let count = (memory.memory_heap_count as usize).min(vk::MAX_MEMORY_HEAPS);
    let local = |i: &usize| {
        memory.memory_heaps[*i]
            .flags
            .contains(vk::MemoryHeapFlags::DEVICE_LOCAL)
    };
    let (total, used) = (0..count).filter(local).fold((0u64, 0u64), |(t, u), i| {
        (
            t.saturating_add(budget.heap_budget[i]),
            u.saturating_add(budget.heap_usage[i]),
        )
    });
    (total > 0).then_some(Vram { total, used })
}

#[cfg(not(any(target_os = "linux", target_os = "windows")))]
fn vulkan(_device: &wgpu::Device, _info: &wgpu::AdapterInfo) -> Option<Vram> {
    None
}
