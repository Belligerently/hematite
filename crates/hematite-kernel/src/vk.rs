// SPDX-License-Identifier: GPL-3.0-or-later
//! The Vulkan device behind Direct3D.
//!
//! One instance and device per process, on the best GPU (discrete, then
//! integrated, then anything else; a CPU implementation like lavapipe last).
//! It needs Vulkan 1.3 (dynamic rendering, extended dynamic state) and
//! `VK_KHR_push_descriptor`; `VK_KHR_swapchain` and the Wayland/Xlib surface
//! extensions are used when present.
//!
//! Work goes into one command buffer at a time ("the recording"): draws
//! and copies are appended, and [`Gpu::flush`] submits them and waits.
//! Anything that needs results on the CPU (`Map` for reading, `Present`)
//! flushes first. Every image lives in `GENERAL` layout, and a full memory
//! barrier separates each operation outside a render pass from the next:
//! simple and correct, not yet fast.

use std::sync::{Mutex, OnceLock};

use ash::vk;

pub(crate) struct Gpu {
    entry: ash::Entry,
    instance: ash::Instance,
    pub physical: vk::PhysicalDevice,
    pub device: ash::Device,
    pub push: ash::khr::push_descriptor::Device,
    swapchain_fn: Option<ash::khr::swapchain::Device>,
    family: u32,
    queue: Mutex<vk::Queue>,
    pool: vk::CommandPool,
    memory: vk::PhysicalDeviceMemoryProperties,
    pub limits: vk::PhysicalDeviceLimits,
    /// The most descriptors one push-descriptor set may hold (32 on most
    /// drivers); bigger layouts use descriptor sets from a pool.
    pub max_push_descriptors: u32,
    pub features: vk::PhysicalDeviceFeatures,
    pub name: String,
    pub vendor: u32,
    pub device_id: u32,
    pub vram: u64,
    rec: Mutex<Recording>,
    /// Completed submissions; work recorded before a value was reached has
    /// finished on the GPU.
    epoch: std::sync::atomic::AtomicU64,
}

/// The command buffer being recorded, the render pass open in it, and
/// handles to destroy once it has run.
#[derive(Default)]
struct Recording {
    cb: Option<vk::CommandBuffer>,
    pass: Option<RenderPass>,
    retired: Vec<Retired>,
}

pub(crate) enum Retired {
    Image(vk::Image, vk::DeviceMemory),
    Buffer(vk::Buffer, vk::DeviceMemory),
    View(vk::ImageView),
    Pool(vk::DescriptorPool),
}

/// What a render pass draws into.
#[derive(Clone, PartialEq, Debug)]
pub(crate) struct RenderPass {
    pub colors: Vec<vk::ImageView>,
    pub depth: Option<(vk::ImageView, bool)>,
    pub extent: vk::Extent2D,
}

// Safety: Vulkan handles are plain integers/pointers; queue access is
// serialized by the mutex, and the pool is only used under the recording
// lock.
unsafe impl Send for Gpu {}
unsafe impl Sync for Gpu {}

/// Counters for `HEMATITE_D3D11_STATS`: submissions, render passes begun,
/// operations recorded outside passes, and time spent waiting (µs).
pub(crate) static STATS: [std::sync::atomic::AtomicU64; 4] = [const { std::sync::atomic::AtomicU64::new(0) }; 4];

fn count(i: usize, n: u64) {
    STATS[i].fetch_add(n, std::sync::atomic::Ordering::Relaxed);
}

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

unsafe fn has_extension(list: &[vk::ExtensionProperties], name: &std::ffi::CStr) -> bool {
    list.iter().any(|e| e.extension_name_as_c_str() == Ok(name))
}

impl Gpu {
    unsafe fn new() -> Result<Gpu, String> {
        let entry = ash::Entry::load().map_err(|e| format!("libvulkan: {e}"))?;
        let available = entry.enumerate_instance_extension_properties(None).unwrap_or_default();
        let mut extensions = Vec::new();
        for ext in [
            ash::khr::surface::NAME,
            ash::khr::wayland_surface::NAME,
            ash::khr::xlib_surface::NAME,
        ] {
            if has_extension(&available, ext) {
                extensions.push(ext.as_ptr());
            }
        }
        let app = vk::ApplicationInfo::default()
            .application_name(c"Hematite")
            .api_version(vk::make_api_version(0, 1, 3, 0));
        let instance = entry
            .create_instance(
                &vk::InstanceCreateInfo::default()
                    .application_info(&app)
                    .enabled_extension_names(&extensions),
                None,
            )
            .map_err(|e| format!("vkCreateInstance: {e}"))?;
        let rank = |t: vk::PhysicalDeviceType| match t {
            vk::PhysicalDeviceType::DISCRETE_GPU => 0,
            vk::PhysicalDeviceType::INTEGRATED_GPU => 1,
            vk::PhysicalDeviceType::VIRTUAL_GPU => 2,
            vk::PhysicalDeviceType::CPU => 4,
            _ => 3,
        };
        let mut candidates = Vec::new();
        let mut why = String::from("no GPU with a graphics queue");
        for p in instance.enumerate_physical_devices().map_err(|e| e.to_string())? {
            let props = instance.get_physical_device_properties(p);
            if props.api_version < vk::make_api_version(0, 1, 3, 0) {
                why = "no GPU with Vulkan 1.3".into();
                continue;
            }
            let exts = instance.enumerate_device_extension_properties(p).unwrap_or_default();
            if !has_extension(&exts, ash::khr::push_descriptor::NAME) {
                why = "no GPU with VK_KHR_push_descriptor".into();
                continue;
            }
            let family = instance
                .get_physical_device_queue_family_properties(p)
                .iter()
                .position(|q| q.queue_flags.contains(vk::QueueFlags::GRAPHICS));
            if let Some(f) = family {
                let swapchain = has_extension(&exts, ash::khr::swapchain::NAME);
                candidates.push((rank(props.device_type), p, f as u32, props, swapchain));
            }
        }
        candidates.sort_by_key(|c| c.0);
        let (_, physical, family, props, swapchain) = candidates.into_iter().next().ok_or(why)?;
        let name = props
            .device_name_as_c_str()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let supported = instance.get_physical_device_features(physical);
        let features = vk::PhysicalDeviceFeatures {
            independent_blend: supported.independent_blend,
            geometry_shader: supported.geometry_shader,
            fill_mode_non_solid: supported.fill_mode_non_solid,
            depth_clamp: supported.depth_clamp,
            sampler_anisotropy: supported.sampler_anisotropy,
            dual_src_blend: supported.dual_src_blend,
            logic_op: supported.logic_op,
            shader_clip_distance: supported.shader_clip_distance,
            image_cube_array: supported.image_cube_array,
            ..Default::default()
        };
        let mut v13 = vk::PhysicalDeviceVulkan13Features::default().dynamic_rendering(true);
        // Draw parameters (BaseInstance), for SV_InstanceID.
        let draw_parameters = {
            let mut v11 = vk::PhysicalDeviceVulkan11Features::default();
            let mut f2 = vk::PhysicalDeviceFeatures2::default().push_next(&mut v11);
            instance.get_physical_device_features2(physical, &mut f2);
            v11.shader_draw_parameters == vk::TRUE
        };
        crate::d3d11::spirv::DRAW_PARAMETERS.store(draw_parameters, std::sync::atomic::Ordering::Relaxed);
        let mut v11 = vk::PhysicalDeviceVulkan11Features::default().shader_draw_parameters(draw_parameters);
        let priorities = [1.0f32];
        let queues = [vk::DeviceQueueCreateInfo::default()
            .queue_family_index(family)
            .queue_priorities(&priorities)];
        let mut dev_exts = vec![ash::khr::push_descriptor::NAME.as_ptr()];
        if swapchain {
            dev_exts.push(ash::khr::swapchain::NAME.as_ptr());
        }
        let device = instance
            .create_device(
                physical,
                &vk::DeviceCreateInfo::default()
                    .queue_create_infos(&queues)
                    .enabled_extension_names(&dev_exts)
                    .enabled_features(&features)
                    .push_next(&mut v13)
                    .push_next(&mut v11),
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
        let vram = (0..memory.memory_heap_count as usize)
            .filter(|&i| memory.memory_heaps[i].flags.contains(vk::MemoryHeapFlags::DEVICE_LOCAL))
            .map(|i| memory.memory_heaps[i].size)
            .max()
            .unwrap_or(0);
        let push = ash::khr::push_descriptor::Device::new(&instance, &device);
        let max_push_descriptors = {
            let mut pd = vk::PhysicalDevicePushDescriptorPropertiesKHR::default();
            let mut p2 = vk::PhysicalDeviceProperties2::default().push_next(&mut pd);
            instance.get_physical_device_properties2(physical, &mut p2);
            pd.max_push_descriptors
        };
        let swapchain_fn = swapchain.then(|| ash::khr::swapchain::Device::new(&instance, &device));
        Ok(Gpu {
            entry,
            instance,
            physical,
            device,
            push,
            swapchain_fn,
            family,
            queue: Mutex::new(queue),
            pool,
            memory,
            limits: props.limits,
            max_push_descriptors,
            features,
            name,
            vendor: props.vendor_id,
            device_id: props.device_id,
            vram,
            rec: Mutex::new(Recording::default()),
            epoch: std::sync::atomic::AtomicU64::new(0),
        })
    }

    pub(crate) fn format_supported(&self, format: vk::Format, usage: vk::FormatFeatureFlags) -> bool {
        let props = unsafe {
            self.instance
                .get_physical_device_format_properties(self.physical, format)
        };
        props.optimal_tiling_features.contains(usage)
    }

    pub(crate) fn buffer_format_supported(&self, format: vk::Format, usage: vk::FormatFeatureFlags) -> bool {
        let props = unsafe {
            self.instance
                .get_physical_device_format_properties(self.physical, format)
        };
        props.buffer_features.contains(usage)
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

    /// A device-local image (2D, arrays, cubes, or 3D when `depth` > 1),
    /// moved to `GENERAL` layout.
    pub(crate) unsafe fn create_image(&self, desc: &ImageDesc) -> Result<Image, String> {
        let cube = desc.cube && desc.layers.is_multiple_of(6);
        let image = self
            .device
            .create_image(
                &vk::ImageCreateInfo::default()
                    .flags({
                        let mut f = if cube {
                            vk::ImageCreateFlags::CUBE_COMPATIBLE
                        } else {
                            vk::ImageCreateFlags::empty()
                        };
                        // Direct3D views may use another format of the same
                        // size than the texture (sRGB views of UNORM or
                        // TYPELESS textures, R32_FLOAT of R32_TYPELESS...).
                        if !is_depth(desc.format) {
                            f |= vk::ImageCreateFlags::MUTABLE_FORMAT;
                        }
                        f
                    })
                    .image_type(if desc.depth > 1 {
                        vk::ImageType::TYPE_3D
                    } else {
                        vk::ImageType::TYPE_2D
                    })
                    .format(desc.format)
                    .extent(vk::Extent3D {
                        width: desc.width,
                        height: desc.height,
                        depth: desc.depth.max(1),
                    })
                    .mip_levels(desc.mips.max(1))
                    .array_layers(desc.layers.max(1))
                    .samples(vk::SampleCountFlags::TYPE_1)
                    .tiling(vk::ImageTiling::OPTIMAL)
                    .usage(desc.usage)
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
        let img = Image {
            format: desc.format,
            image,
            memory,
            aspect: desc.aspect,
            mips: desc.mips.max(1),
            layers: desc.layers.max(1),
        };
        self.outside(|cb| {
            let barrier = vk::ImageMemoryBarrier::default()
                .old_layout(vk::ImageLayout::UNDEFINED)
                .new_layout(vk::ImageLayout::GENERAL)
                .dst_access_mask(vk::AccessFlags::MEMORY_READ | vk::AccessFlags::MEMORY_WRITE)
                .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                .image(image)
                .subresource_range(img.range());
            self.device.cmd_pipeline_barrier(
                cb,
                vk::PipelineStageFlags::TOP_OF_PIPE,
                vk::PipelineStageFlags::ALL_COMMANDS,
                vk::DependencyFlags::empty(),
                &[],
                &[],
                &[barrier],
            );
        });
        Ok(img)
    }

    /// A buffer: host-visible (mapped for its whole life) or device-local.
    pub(crate) unsafe fn create_buffer(
        &self,
        size: u64,
        usage: vk::BufferUsageFlags,
        host: bool,
    ) -> Result<Buffer, String> {
        let buffer = self
            .device
            .create_buffer(
                &vk::BufferCreateInfo::default()
                    .size(size.max(4))
                    .usage(usage | vk::BufferUsageFlags::TRANSFER_SRC | vk::BufferUsageFlags::TRANSFER_DST)
                    .sharing_mode(vk::SharingMode::EXCLUSIVE),
                None,
            )
            .map_err(|e| format!("vkCreateBuffer: {e}"))?;
        let reqs = self.device.get_buffer_memory_requirements(buffer);
        let wanted = if host {
            vk::MemoryPropertyFlags::HOST_VISIBLE | vk::MemoryPropertyFlags::HOST_COHERENT
        } else {
            vk::MemoryPropertyFlags::DEVICE_LOCAL
        };
        let memory = match self.allocate(reqs, wanted) {
            Ok(m) => m,
            Err(e) => {
                self.device.destroy_buffer(buffer, None);
                return Err(e);
            }
        };
        self.device
            .bind_buffer_memory(buffer, memory, 0)
            .map_err(|e| e.to_string())?;
        let ptr = if host {
            self.device
                .map_memory(memory, 0, vk::WHOLE_SIZE, vk::MemoryMapFlags::empty())
                .map_err(|e| format!("vkMapMemory: {e}"))? as usize
        } else {
            0
        };
        Ok(Buffer {
            buffer,
            memory,
            ptr,
            size,
        })
    }

    /// A host-visible buffer for copies.
    pub(crate) unsafe fn create_host_buffer(&self, size: u64) -> Result<HostBuffer, String> {
        self.create_buffer(size, vk::BufferUsageFlags::empty(), true)
    }

    pub(crate) unsafe fn create_view(
        &self,
        image: vk::Image,
        kind: vk::ImageViewType,
        format: vk::Format,
        range: vk::ImageSubresourceRange,
    ) -> Result<View, String> {
        self.create_view_mapped(image, kind, format, range, vk::ComponentMapping::default())
    }

    /// A view whose channels are remapped (alpha-only formats, for one).
    pub(crate) unsafe fn create_view_mapped(
        &self,
        image: vk::Image,
        kind: vk::ImageViewType,
        format: vk::Format,
        range: vk::ImageSubresourceRange,
        components: vk::ComponentMapping,
    ) -> Result<View, String> {
        self.device
            .create_image_view(
                &vk::ImageViewCreateInfo::default()
                    .image(image)
                    .view_type(kind)
                    .format(format)
                    .components(components)
                    .subresource_range(range),
                None,
            )
            .map(|view| View { view })
            .map_err(|e| format!("vkCreateImageView: {e}"))
    }

    // -------------------------------------------------------------- recording

    unsafe fn begin(&self, rec: &mut Recording) -> vk::CommandBuffer {
        if let Some(cb) = rec.cb {
            return cb;
        }
        let cb = self
            .device
            .allocate_command_buffers(
                &vk::CommandBufferAllocateInfo::default()
                    .command_pool(self.pool)
                    .level(vk::CommandBufferLevel::PRIMARY)
                    .command_buffer_count(1),
            )
            .expect("vkAllocateCommandBuffers")[0];
        self.device
            .begin_command_buffer(
                cb,
                &vk::CommandBufferBeginInfo::default().flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT),
            )
            .expect("vkBeginCommandBuffer");
        rec.cb = Some(cb);
        cb
    }

    unsafe fn barrier(&self, cb: vk::CommandBuffer) {
        let b = vk::MemoryBarrier::default()
            .src_access_mask(vk::AccessFlags::MEMORY_WRITE)
            .dst_access_mask(vk::AccessFlags::MEMORY_READ | vk::AccessFlags::MEMORY_WRITE);
        self.device.cmd_pipeline_barrier(
            cb,
            vk::PipelineStageFlags::ALL_COMMANDS,
            vk::PipelineStageFlags::ALL_COMMANDS,
            vk::DependencyFlags::empty(),
            &[b],
            &[],
            &[],
        );
    }

    unsafe fn end_pass(&self, rec: &mut Recording) {
        if rec.pass.take().is_some() {
            let cb = rec.cb.expect("a pass needs a command buffer");
            self.device.cmd_end_rendering(cb);
            self.barrier(cb);
        }
    }

    /// Record work outside any render pass, fenced by barriers.
    pub(crate) unsafe fn outside<R>(&self, f: impl FnOnce(vk::CommandBuffer) -> R) -> R {
        let mut rec = self.rec.lock().unwrap_or_else(|e| e.into_inner());
        count(2, 1);
        self.end_pass(&mut rec);
        let cb = self.begin(&mut rec);
        self.barrier(cb);
        let r = f(cb);
        self.barrier(cb);
        r
    }

    /// Record work inside `pass` (beginning it unless it's already open).
    pub(crate) unsafe fn inside<R>(&self, pass: &RenderPass, f: impl FnOnce(vk::CommandBuffer) -> R) -> R {
        let mut rec = self.rec.lock().unwrap_or_else(|e| e.into_inner());
        if rec.pass.as_ref() != Some(pass) {
            self.end_pass(&mut rec);
            let cb = self.begin(&mut rec);
            let colors: Vec<_> = pass
                .colors
                .iter()
                .map(|&v| {
                    vk::RenderingAttachmentInfo::default()
                        .image_view(v)
                        .image_layout(vk::ImageLayout::GENERAL)
                        .load_op(if v == vk::ImageView::null() {
                            vk::AttachmentLoadOp::DONT_CARE
                        } else {
                            vk::AttachmentLoadOp::LOAD
                        })
                        .store_op(vk::AttachmentStoreOp::STORE)
                })
                .collect();
            let depth = pass.depth.map(|(v, _)| {
                vk::RenderingAttachmentInfo::default()
                    .image_view(v)
                    .image_layout(vk::ImageLayout::GENERAL)
                    .load_op(vk::AttachmentLoadOp::LOAD)
                    .store_op(vk::AttachmentStoreOp::STORE)
            });
            let mut info = vk::RenderingInfo::default()
                .render_area(vk::Rect2D {
                    offset: vk::Offset2D::default(),
                    extent: pass.extent,
                })
                .layer_count(1)
                .color_attachments(&colors);
            if let Some(d) = depth.as_ref() {
                info = info.depth_attachment(d);
                if pass.depth.is_some_and(|(_, stencil)| stencil) {
                    info = info.stencil_attachment(d);
                }
            }
            self.device.cmd_begin_rendering(cb, &info);
            count(1, 1);
            rec.pass = Some(pass.clone());
        }
        f(rec.cb.expect("recording"))
    }

    /// The number of submissions that have completed.
    pub(crate) fn epoch(&self) -> u64 {
        self.epoch.load(std::sync::atomic::Ordering::Acquire)
    }

    /// Whether `pass` is the open render pass.
    pub(crate) fn in_pass(&self, pass: &RenderPass) -> bool {
        self.rec.lock().unwrap_or_else(|e| e.into_inner()).pass.as_ref() == Some(pass)
    }

    /// Submit what has been recorded and wait for it.
    pub(crate) unsafe fn flush(&self) -> Result<(), String> {
        self.flush_with(vk::Semaphore::null(), vk::Semaphore::null())
    }

    /// `flush`, waiting on and signaling semaphores (for presentation).
    pub(crate) unsafe fn flush_with(&self, wait: vk::Semaphore, signal: vk::Semaphore) -> Result<(), String> {
        let mut rec = self.rec.lock().unwrap_or_else(|e| e.into_inner());
        if rec.cb.is_none() && wait == vk::Semaphore::null() && signal == vk::Semaphore::null() {
            self.destroy_retired(&mut rec);
            return Ok(());
        }
        self.end_pass(&mut rec);
        let cb = self.begin(&mut rec);
        rec.cb = None;
        self.device.end_command_buffer(cb).map_err(|e| e.to_string())?;
        let fence = self
            .device
            .create_fence(&vk::FenceCreateInfo::default(), None)
            .map_err(|e| e.to_string())?;
        let cbs = [cb];
        let waits = [wait];
        let stages = [vk::PipelineStageFlags::ALL_COMMANDS];
        let signals = [signal];
        let mut submit = vk::SubmitInfo::default().command_buffers(&cbs);
        if wait != vk::Semaphore::null() {
            submit = submit.wait_semaphores(&waits).wait_dst_stage_mask(&stages);
        }
        if signal != vk::Semaphore::null() {
            submit = submit.signal_semaphores(&signals);
        }
        let started = std::time::Instant::now();
        let r = {
            let queue = self.queue.lock().unwrap_or_else(|e| e.into_inner());
            self.device
                .queue_submit(*queue, &[submit], fence)
                .and_then(|_| self.device.wait_for_fences(&[fence], true, u64::MAX))
        };
        count(0, 1);
        count(3, started.elapsed().as_micros() as u64);
        self.device.destroy_fence(fence, None);
        self.device.free_command_buffers(self.pool, &cbs);
        self.epoch.fetch_add(1, std::sync::atomic::Ordering::Release);
        self.destroy_retired(&mut rec);
        r.map_err(|e| format!("vkQueueSubmit: {e}"))
    }

    unsafe fn destroy_retired(&self, rec: &mut Recording) {
        for r in rec.retired.drain(..) {
            match r {
                Retired::Image(i, m) => {
                    self.device.destroy_image(i, None);
                    self.device.free_memory(m, None);
                }
                Retired::Buffer(b, m) => {
                    self.device.destroy_buffer(b, None);
                    self.device.free_memory(m, None);
                }
                Retired::View(v) => self.device.destroy_image_view(v, None),
                Retired::Pool(p) => self.device.destroy_descriptor_pool(p, None),
            }
        }
    }

    /// Destroy now, or after the recording that may use it has run.
    pub(crate) fn retire(&self, r: Retired) {
        let mut rec = self.rec.lock().unwrap_or_else(|e| e.into_inner());
        if rec.cb.is_some() {
            rec.retired.push(r);
        } else {
            rec.retired.push(r);
            unsafe { self.destroy_retired(&mut rec) };
        }
    }

    /// Record commands and run them to completion.
    pub(crate) unsafe fn submit(&self, record: impl FnOnce(vk::CommandBuffer)) -> Result<(), String> {
        self.outside(record);
        self.flush()
    }

    // -------------------------------------------------------------- presentation

    /// A surface for the window behind `CoreWindow`.
    pub(crate) unsafe fn create_surface(&self, native: crate::window::Native) -> Result<Surface, String> {
        let swapchain_fn = self.swapchain_fn.as_ref().ok_or("the GPU has no VK_KHR_swapchain")?;
        let surface = match native {
            crate::window::Native::Wayland { display, surface } => {
                ash::khr::wayland_surface::Instance::new(&self.entry, &self.instance)
                    .create_wayland_surface(
                        &vk::WaylandSurfaceCreateInfoKHR::default()
                            .display(display as *mut _)
                            .surface(surface as *mut _),
                        None,
                    )
                    .map_err(|e| format!("vkCreateWaylandSurfaceKHR: {e}"))?
            }
            crate::window::Native::Xlib { display, window, .. } => {
                ash::khr::xlib_surface::Instance::new(&self.entry, &self.instance)
                    .create_xlib_surface(
                        &vk::XlibSurfaceCreateInfoKHR::default()
                            .dpy(display as *mut _)
                            .window(window as vk::Window),
                        None,
                    )
                    .map_err(|e| format!("vkCreateXlibSurfaceKHR: {e}"))?
            }
        };
        let surface_fn = ash::khr::surface::Instance::new(&self.entry, &self.instance);
        if !surface_fn
            .get_physical_device_surface_support(self.physical, self.family, surface)
            .unwrap_or(false)
        {
            surface_fn.destroy_surface(surface, None);
            return Err("the GPU can't present to this window".into());
        }
        let _ = swapchain_fn;
        let sem = || {
            self.device
                .create_semaphore(&vk::SemaphoreCreateInfo::default(), None)
                .map_err(|e| e.to_string())
        };
        Ok(Surface {
            surface,
            swapchain: vk::SwapchainKHR::null(),
            images: Vec::new(),
            format: vk::Format::UNDEFINED,
            srgb: false,
            extent: vk::Extent2D::default(),
            vsync: true,
            acquired: sem()?,
            rendered: sem()?,
        })
    }

    unsafe fn rebuild_swapchain(&self, s: &mut Surface, size: (u32, u32), vsync: bool) -> Result<(), String> {
        let sf = ash::khr::surface::Instance::new(&self.entry, &self.instance);
        let swapchain_fn = self.swapchain_fn.as_ref().ok_or("no VK_KHR_swapchain")?;
        let caps = sf
            .get_physical_device_surface_capabilities(self.physical, s.surface)
            .map_err(|e| e.to_string())?;
        let formats = sf
            .get_physical_device_surface_formats(self.physical, s.surface)
            .map_err(|e| e.to_string())?;
        let preferred: [vk::Format; 2] = if s.srgb {
            [vk::Format::B8G8R8A8_SRGB, vk::Format::R8G8B8A8_SRGB]
        } else {
            [vk::Format::B8G8R8A8_UNORM, vk::Format::R8G8B8A8_UNORM]
        };
        let format = formats
            .iter()
            .find(|f| f.format == preferred[0])
            .or_else(|| formats.iter().find(|f| f.format == preferred[1]))
            .or(formats.first())
            .copied()
            .ok_or("the surface has no formats")?;
        let modes = sf
            .get_physical_device_surface_present_modes(self.physical, s.surface)
            .unwrap_or_default();
        let mode = if vsync {
            vk::PresentModeKHR::FIFO
        } else if modes.contains(&vk::PresentModeKHR::MAILBOX) {
            vk::PresentModeKHR::MAILBOX
        } else if modes.contains(&vk::PresentModeKHR::IMMEDIATE) {
            vk::PresentModeKHR::IMMEDIATE
        } else {
            vk::PresentModeKHR::FIFO
        };
        let extent = if caps.current_extent.width != u32::MAX {
            caps.current_extent
        } else {
            vk::Extent2D {
                width: size
                    .0
                    .clamp(caps.min_image_extent.width, caps.max_image_extent.width.max(1)),
                height: size
                    .1
                    .clamp(caps.min_image_extent.height, caps.max_image_extent.height.max(1)),
            }
        };
        if extent.width == 0 || extent.height == 0 {
            return Err("the window is minimized".into());
        }
        let mut count = caps.min_image_count + 1;
        if caps.max_image_count != 0 {
            count = count.min(caps.max_image_count);
        }
        let old = s.swapchain;
        let swapchain = swapchain_fn
            .create_swapchain(
                &vk::SwapchainCreateInfoKHR::default()
                    .surface(s.surface)
                    .min_image_count(count)
                    .image_format(format.format)
                    .image_color_space(format.color_space)
                    .image_extent(extent)
                    .image_array_layers(1)
                    .image_usage(vk::ImageUsageFlags::TRANSFER_DST | vk::ImageUsageFlags::COLOR_ATTACHMENT)
                    .image_sharing_mode(vk::SharingMode::EXCLUSIVE)
                    .pre_transform(vk::SurfaceTransformFlagsKHR::IDENTITY)
                    .composite_alpha(
                        if caps
                            .supported_composite_alpha
                            .contains(vk::CompositeAlphaFlagsKHR::OPAQUE)
                        {
                            vk::CompositeAlphaFlagsKHR::OPAQUE
                        } else {
                            vk::CompositeAlphaFlagsKHR::INHERIT
                        },
                    )
                    .present_mode(mode)
                    .clipped(true)
                    .old_swapchain(old),
                None,
            )
            .map_err(|e| format!("vkCreateSwapchainKHR: {e}"))?;
        if old != vk::SwapchainKHR::null() {
            swapchain_fn.destroy_swapchain(old, None);
        }
        s.swapchain = swapchain;
        s.images = swapchain_fn
            .get_swapchain_images(swapchain)
            .map_err(|e| e.to_string())?;
        s.format = format.format;
        s.extent = extent;
        s.vsync = vsync;
        Ok(())
    }

    /// Show `src` (whole image, scaled to the window) in the surface.
    pub(crate) unsafe fn present(
        &self,
        s: &mut Surface,
        src: &Image,
        src_size: (u32, u32),
        window: (u32, u32),
        vsync: bool,
    ) -> Result<(), String> {
        let swapchain_fn = self.swapchain_fn.as_ref().ok_or("no VK_KHR_swapchain")?;
        self.flush()?;
        let srgb = is_srgb(src.format);
        if s.srgb != srgb {
            s.srgb = srgb;
            s.extent = vk::Extent2D::default(); // force a rebuild with the other format
        }
        if s.swapchain == vk::SwapchainKHR::null() || s.vsync != vsync || (s.extent.width, s.extent.height) != window {
            self.rebuild_swapchain(s, window, vsync)?;
        }
        let index = match swapchain_fn.acquire_next_image(s.swapchain, u64::MAX, s.acquired, vk::Fence::null()) {
            Ok((i, _)) => i,
            Err(vk::Result::ERROR_OUT_OF_DATE_KHR) => {
                self.rebuild_swapchain(s, window, vsync)?;
                swapchain_fn
                    .acquire_next_image(s.swapchain, u64::MAX, s.acquired, vk::Fence::null())
                    .map_err(|e| format!("vkAcquireNextImageKHR: {e}"))?
                    .0
            }
            Err(e) => return Err(format!("vkAcquireNextImageKHR: {e}")),
        };
        let target = s.images[index as usize];
        let extent = s.extent;
        self.outside(|cb| {
            let range = range(vk::ImageAspectFlags::COLOR);
            let to_dst = vk::ImageMemoryBarrier::default()
                .old_layout(vk::ImageLayout::UNDEFINED)
                .new_layout(vk::ImageLayout::TRANSFER_DST_OPTIMAL)
                .dst_access_mask(vk::AccessFlags::TRANSFER_WRITE)
                .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                .image(target)
                .subresource_range(range);
            self.device.cmd_pipeline_barrier(
                cb,
                vk::PipelineStageFlags::ALL_COMMANDS,
                vk::PipelineStageFlags::TRANSFER,
                vk::DependencyFlags::empty(),
                &[],
                &[],
                &[to_dst],
            );
            let blit = vk::ImageBlit::default()
                .src_subresource(layers(vk::ImageAspectFlags::COLOR))
                .src_offsets([
                    vk::Offset3D::default(),
                    vk::Offset3D {
                        x: src_size.0 as i32,
                        y: src_size.1 as i32,
                        z: 1,
                    },
                ])
                .dst_subresource(layers(vk::ImageAspectFlags::COLOR))
                .dst_offsets([
                    vk::Offset3D::default(),
                    vk::Offset3D {
                        x: extent.width as i32,
                        y: extent.height as i32,
                        z: 1,
                    },
                ]);
            self.device.cmd_blit_image(
                cb,
                src.image,
                vk::ImageLayout::GENERAL,
                target,
                vk::ImageLayout::TRANSFER_DST_OPTIMAL,
                &[blit],
                vk::Filter::LINEAR,
            );
            let to_present = vk::ImageMemoryBarrier::default()
                .old_layout(vk::ImageLayout::TRANSFER_DST_OPTIMAL)
                .new_layout(vk::ImageLayout::PRESENT_SRC_KHR)
                .src_access_mask(vk::AccessFlags::TRANSFER_WRITE)
                .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                .image(target)
                .subresource_range(range);
            self.device.cmd_pipeline_barrier(
                cb,
                vk::PipelineStageFlags::TRANSFER,
                vk::PipelineStageFlags::BOTTOM_OF_PIPE,
                vk::DependencyFlags::empty(),
                &[],
                &[],
                &[to_present],
            );
        });
        self.flush_with(s.acquired, s.rendered)?;
        let swapchains = [s.swapchain];
        let indices = [index];
        let waits = [s.rendered];
        let r = {
            let queue = self.queue.lock().unwrap_or_else(|e| e.into_inner());
            swapchain_fn.queue_present(
                *queue,
                &vk::PresentInfoKHR::default()
                    .wait_semaphores(&waits)
                    .swapchains(&swapchains)
                    .image_indices(&indices),
            )
        };
        match r {
            Ok(_) | Err(vk::Result::ERROR_OUT_OF_DATE_KHR) => Ok(()),
            Err(e) => Err(format!("vkQueuePresentKHR: {e}")),
        }
    }

    pub(crate) unsafe fn destroy_surface(&self, s: &mut Surface) {
        let _ = self.flush();
        let _ = self.device.device_wait_idle();
        if let Some(f) = self.swapchain_fn.as_ref() {
            if s.swapchain != vk::SwapchainKHR::null() {
                f.destroy_swapchain(s.swapchain, None);
            }
        }
        ash::khr::surface::Instance::new(&self.entry, &self.instance).destroy_surface(s.surface, None);
        self.device.destroy_semaphore(s.acquired, None);
        self.device.destroy_semaphore(s.rendered, None);
        s.swapchain = vk::SwapchainKHR::null();
    }
}

/// A window surface and its swapchain.
pub(crate) struct Surface {
    surface: vk::SurfaceKHR,
    swapchain: vk::SwapchainKHR,
    images: Vec<vk::Image>,
    format: vk::Format,
    /// The swapchain uses an sRGB format (for sRGB back buffers, so the
    /// blit doesn't decode them to linear).
    srgb: bool,
    extent: vk::Extent2D,
    vsync: bool,
    acquired: vk::Semaphore,
    rendered: vk::Semaphore,
}

unsafe impl Send for Surface {}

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

pub(crate) struct ImageDesc {
    pub width: u32,
    pub height: u32,
    pub depth: u32,
    pub mips: u32,
    pub layers: u32,
    pub format: vk::Format,
    pub usage: vk::ImageUsageFlags,
    pub aspect: vk::ImageAspectFlags,
    pub cube: bool,
}

pub(crate) struct Image {
    pub image: vk::Image,
    pub format: vk::Format,
    memory: vk::DeviceMemory,
    pub aspect: vk::ImageAspectFlags,
    pub mips: u32,
    pub layers: u32,
}

impl Image {
    pub(crate) fn range(&self) -> vk::ImageSubresourceRange {
        vk::ImageSubresourceRange {
            aspect_mask: self.aspect,
            base_mip_level: 0,
            level_count: self.mips,
            base_array_layer: 0,
            layer_count: self.layers,
        }
    }
}

impl Drop for Image {
    fn drop(&mut self) {
        if let Some(g) = gpu() {
            g.retire(Retired::Image(self.image, self.memory));
        }
    }
}

pub(crate) struct View {
    pub view: vk::ImageView,
}

impl Drop for View {
    fn drop(&mut self) {
        if let Some(g) = gpu() {
            g.retire(Retired::View(self.view));
        }
    }
}

pub(crate) struct Buffer {
    pub buffer: vk::Buffer,
    memory: vk::DeviceMemory,
    /// Mapped address (host-visible buffers), else 0.
    pub ptr: usize,
    pub size: u64,
}

pub(crate) type HostBuffer = Buffer;

impl Drop for Buffer {
    fn drop(&mut self) {
        if let Some(g) = gpu() {
            if self.ptr != 0 {
                unsafe { g.device.unmap_memory(self.memory) };
            }
            g.retire(Retired::Buffer(self.buffer, self.memory));
        }
    }
}

/// Depth/stencil formats (never viewed as another format).
fn is_depth(f: vk::Format) -> bool {
    matches!(
        f,
        vk::Format::D16_UNORM
            | vk::Format::D32_SFLOAT
            | vk::Format::D24_UNORM_S8_UINT
            | vk::Format::D32_SFLOAT_S8_UINT
            | vk::Format::X8_D24_UNORM_PACK32
            | vk::Format::D16_UNORM_S8_UINT
            | vk::Format::S8_UINT
    )
}

fn is_srgb(f: vk::Format) -> bool {
    matches!(
        f,
        vk::Format::B8G8R8A8_SRGB | vk::Format::R8G8B8A8_SRGB | vk::Format::A8B8G8R8_SRGB_PACK32
    )
}
