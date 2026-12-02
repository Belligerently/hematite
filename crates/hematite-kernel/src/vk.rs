// SPDX-License-Identifier: GPL-3.0-or-later
//! The Vulkan device behind Direct3D.
//!
//! One instance and device per process, on the best GPU (discrete, then
//! integrated, then anything else; a CPU implementation like lavapipe last).
//! Work is recorded and submitted synchronously for now: each operation
//! waits for the GPU before returning. That's slow but simple, and enough
//! until command batching exists.

use std::ffi::c_void;
use std::sync::{Mutex, OnceLock};

use ash::vk;

pub(crate) struct Gpu {
    _entry: ash::Entry,
    instance: ash::Instance,
    pub physical: vk::PhysicalDevice,
    pub device: ash::Device,
    queue: Mutex<vk::Queue>,
    pool: vk::CommandPool,
    memory: vk::PhysicalDeviceMemoryProperties,
    pub name: String,
}

// Safety: Vulkan handles are plain integers/pointers; queue access is
// serialized by the mutex, and the pool is only used under it.
unsafe impl Send for Gpu {}
unsafe impl Sync for Gpu {}

/// The process's GPU, or `None` without a usable Vulkan driver.
pub(crate) fn gpu() -> Option<&'static Gpu> {
    static GPU: OnceLock<Option<Gpu>> = OnceLock::new();
    GPU.get_or_init(|| match unsafe { Gpu::new() } {
        Ok(g) => {
            eprintln!("hematite: Direct3D on Vulkan: {}", g.name);
            Some(g)
        }
        Err(e) => {
            eprintln!("hematite: no Vulkan device for Direct3D ({e})");
            None
        }
    })
    .as_ref()
}

impl Gpu {
    unsafe fn new() -> Result<Gpu, String> {
        let entry = ash::Entry::load().map_err(|e| format!("libvulkan: {e}"))?;
        let app = vk::ApplicationInfo::default()
            .application_name(c"Hematite")
            .api_version(vk::make_api_version(0, 1, 1, 0));
        let instance = entry
            .create_instance(&vk::InstanceCreateInfo::default().application_info(&app), None)
            .map_err(|e| format!("vkCreateInstance: {e}"))?;
        let rank = |t: vk::PhysicalDeviceType| match t {
            vk::PhysicalDeviceType::DISCRETE_GPU => 0,
            vk::PhysicalDeviceType::INTEGRATED_GPU => 1,
            vk::PhysicalDeviceType::VIRTUAL_GPU => 2,
            vk::PhysicalDeviceType::CPU => 4,
            _ => 3,
        };
        let mut candidates = Vec::new();
        for p in instance.enumerate_physical_devices().map_err(|e| e.to_string())? {
            let props = instance.get_physical_device_properties(p);
            let family = instance
                .get_physical_device_queue_family_properties(p)
                .iter()
                .position(|q| q.queue_flags.contains(vk::QueueFlags::GRAPHICS));
            if let Some(f) = family {
                candidates.push((rank(props.device_type), p, f as u32, props));
            }
        }
        candidates.sort_by_key(|c| c.0);
        let (_, physical, family, props) = candidates.into_iter().next().ok_or("no GPU with a graphics queue")?;
        let name = props
            .device_name_as_c_str()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let priorities = [1.0f32];
        let queues = [vk::DeviceQueueCreateInfo::default()
            .queue_family_index(family)
            .queue_priorities(&priorities)];
        let device = instance
            .create_device(
                physical,
                &vk::DeviceCreateInfo::default().queue_create_infos(&queues),
                None,
            )
            .map_err(|e| format!("vkCreateDevice: {e}"))?;
        let queue = device.get_device_queue(family, 0);
        let pool = device
            .create_command_pool(
                &vk::CommandPoolCreateInfo::default()
                    .queue_family_index(family)
                    .flags(vk::CommandPoolCreateFlags::RESET_COMMAND_BUFFER),
                None,
            )
            .map_err(|e| e.to_string())?;
        let memory = instance.get_physical_device_memory_properties(physical);
        Ok(Gpu {
            _entry: entry,
            instance,
            physical,
            device,
            queue: Mutex::new(queue),
            pool,
            memory,
            name,
        })
    }

    pub(crate) fn format_supported(&self, format: vk::Format, usage: vk::FormatFeatureFlags) -> bool {
        let props = unsafe {
            self.instance
                .get_physical_device_format_properties(self.physical, format)
        };
        props.optimal_tiling_features.contains(usage)
    }

    fn memory_type(&self, bits: u32, wanted: vk::MemoryPropertyFlags) -> Option<u32> {
        (0..self.memory.memory_type_count)
            .find(|&i| bits & (1 << i) != 0 && self.memory.memory_types[i as usize].property_flags.contains(wanted))
    }

    unsafe fn allocate(
        &self,
        reqs: vk::MemoryRequirements,
        wanted: vk::MemoryPropertyFlags,
    ) -> Result<vk::DeviceMemory, String> {
        let index = self
            .memory_type(reqs.memory_type_bits, wanted)
            .ok_or("no suitable memory type")?;
        self.device
            .allocate_memory(
                &vk::MemoryAllocateInfo::default()
                    .allocation_size(reqs.size)
                    .memory_type_index(index),
                None,
            )
            .map_err(|e| format!("vkAllocateMemory: {e}"))
    }

    /// A device-local 2D image.
    pub(crate) unsafe fn create_image(
        &self,
        width: u32,
        height: u32,
        format: vk::Format,
        usage: vk::ImageUsageFlags,
    ) -> Result<Image, String> {
        let image = self
            .device
            .create_image(
                &vk::ImageCreateInfo::default()
                    .image_type(vk::ImageType::TYPE_2D)
                    .format(format)
                    .extent(vk::Extent3D {
                        width,
                        height,
                        depth: 1,
                    })
                    .mip_levels(1)
                    .array_layers(1)
                    .samples(vk::SampleCountFlags::TYPE_1)
                    .tiling(vk::ImageTiling::OPTIMAL)
                    .usage(usage)
                    .initial_layout(vk::ImageLayout::UNDEFINED),
                None,
            )
            .map_err(|e| format!("vkCreateImage: {e}"))?;
        let reqs = self.device.get_image_memory_requirements(image);
        let memory = match self.allocate(reqs, vk::MemoryPropertyFlags::DEVICE_LOCAL) {
            Ok(m) => m,
            Err(e) => {
                self.device.destroy_image(image, None);
                return Err(e);
            }
        };
        self.device
            .bind_image_memory(image, memory, 0)
            .map_err(|e| e.to_string())?;
        Ok(Image {
            image,
            memory,
            layout: Mutex::new(vk::ImageLayout::UNDEFINED),
        })
    }

    /// A host-visible, coherent buffer, mapped for its whole life.
    pub(crate) unsafe fn create_host_buffer(&self, size: u64) -> Result<HostBuffer, String> {
        let buffer = self
            .device
            .create_buffer(
                &vk::BufferCreateInfo::default()
                    .size(size.max(1))
                    .usage(vk::BufferUsageFlags::TRANSFER_SRC | vk::BufferUsageFlags::TRANSFER_DST)
                    .sharing_mode(vk::SharingMode::EXCLUSIVE),
                None,
            )
            .map_err(|e| format!("vkCreateBuffer: {e}"))?;
        let reqs = self.device.get_buffer_memory_requirements(buffer);
        let memory = self.allocate(
            reqs,
            vk::MemoryPropertyFlags::HOST_VISIBLE | vk::MemoryPropertyFlags::HOST_COHERENT,
        )?;
        self.device
            .bind_buffer_memory(buffer, memory, 0)
            .map_err(|e| e.to_string())?;
        let ptr = self
            .device
            .map_memory(memory, 0, vk::WHOLE_SIZE, vk::MemoryMapFlags::empty())
            .map_err(|e| format!("vkMapMemory: {e}"))?;
        Ok(HostBuffer {
            buffer,
            memory,
            ptr: ptr as usize,
            size,
        })
    }

    /// Record commands and run them to completion.
    pub(crate) unsafe fn submit(&self, record: impl FnOnce(vk::CommandBuffer)) -> Result<(), String> {
        let queue = self.queue.lock().unwrap_or_else(|e| e.into_inner());
        let cb = self
            .device
            .allocate_command_buffers(
                &vk::CommandBufferAllocateInfo::default()
                    .command_pool(self.pool)
                    .level(vk::CommandBufferLevel::PRIMARY)
                    .command_buffer_count(1),
            )
            .map_err(|e| e.to_string())?[0];
        self.device
            .begin_command_buffer(
                cb,
                &vk::CommandBufferBeginInfo::default().flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT),
            )
            .map_err(|e| e.to_string())?;
        record(cb);
        self.device.end_command_buffer(cb).map_err(|e| e.to_string())?;
        let fence = self
            .device
            .create_fence(&vk::FenceCreateInfo::default(), None)
            .map_err(|e| e.to_string())?;
        let cbs = [cb];
        let r = self
            .device
            .queue_submit(*queue, &[vk::SubmitInfo::default().command_buffers(&cbs)], fence)
            .and_then(|_| self.device.wait_for_fences(&[fence], true, u64::MAX));
        self.device.destroy_fence(fence, None);
        self.device.free_command_buffers(self.pool, &cbs);
        r.map_err(|e| format!("vkQueueSubmit: {e}"))
    }

    /// Move `image` to `layout` (recorded into `cb`).
    pub(crate) unsafe fn transition(
        &self,
        cb: vk::CommandBuffer,
        image: &Image,
        aspect: vk::ImageAspectFlags,
        layout: vk::ImageLayout,
    ) {
        let mut current = image.layout.lock().unwrap_or_else(|e| e.into_inner());
        if *current == layout {
            return;
        }
        let barrier = vk::ImageMemoryBarrier::default()
            .old_layout(*current)
            .new_layout(layout)
            .src_access_mask(vk::AccessFlags::MEMORY_WRITE)
            .dst_access_mask(vk::AccessFlags::MEMORY_READ | vk::AccessFlags::MEMORY_WRITE)
            .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
            .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
            .image(image.image)
            .subresource_range(range(aspect));
        self.device.cmd_pipeline_barrier(
            cb,
            vk::PipelineStageFlags::ALL_COMMANDS,
            vk::PipelineStageFlags::ALL_COMMANDS,
            vk::DependencyFlags::empty(),
            &[],
            &[],
            &[barrier],
        );
        *current = layout;
    }
}

pub(crate) fn range(aspect: vk::ImageAspectFlags) -> vk::ImageSubresourceRange {
    vk::ImageSubresourceRange {
        aspect_mask: aspect,
        base_mip_level: 0,
        level_count: 1,
        base_array_layer: 0,
        layer_count: 1,
    }
}

pub(crate) fn layers(aspect: vk::ImageAspectFlags) -> vk::ImageSubresourceLayers {
    vk::ImageSubresourceLayers {
        aspect_mask: aspect,
        mip_level: 0,
        base_array_layer: 0,
        layer_count: 1,
    }
}

pub(crate) struct Image {
    pub image: vk::Image,
    memory: vk::DeviceMemory,
    /// The layout the image is in after the last submitted work.
    pub layout: Mutex<vk::ImageLayout>,
}

impl Drop for Image {
    fn drop(&mut self) {
        if let Some(g) = gpu() {
            unsafe {
                g.device.destroy_image(self.image, None);
                g.device.free_memory(self.memory, None);
            }
        }
    }
}

pub(crate) struct HostBuffer {
    pub buffer: vk::Buffer,
    memory: vk::DeviceMemory,
    /// Mapped address.
    pub ptr: usize,
    pub size: u64,
}

impl HostBuffer {
    pub(crate) fn as_ptr(&self) -> *mut c_void {
        self.ptr as *mut c_void
    }
}

impl Drop for HostBuffer {
    fn drop(&mut self) {
        if let Some(g) = gpu() {
            unsafe {
                g.device.unmap_memory(self.memory);
                g.device.destroy_buffer(self.buffer, None);
                g.device.free_memory(self.memory, None);
            }
        }
    }
}
