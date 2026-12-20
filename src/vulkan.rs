//! Native Win32 Vulkan 1.3. One pending submission, a reusable coherent
//! upload buffer, and one presentation semaphore per swapchain image.
use anyhow::{Context, Result, ensure};
use ash::{Entry, khr, vk};
use egui::{
    TextureId,
    epaint::{ClippedPrimitive, ImageData, Primitive},
};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::collections::HashMap;
use winit::window::Window;

const RGBA: vk::Format = vk::Format::R8G8B8A8_UNORM;
const COLOR: vk::ImageSubresourceRange = vk::ImageSubresourceRange {
    aspect_mask: vk::ImageAspectFlags::COLOR,
    base_mip_level: 0,
    level_count: 1,
    base_array_layer: 0,
    layer_count: 1,
};

struct Surface {
    _entry: Entry,
    instance: ash::Instance,
    ext: khr::surface::Instance,
    handle: vk::SurfaceKHR,
}
impl Surface {
    fn new(window: &Window) -> Result<Self> {
        let RawWindowHandle::Win32(win) = window.window_handle()?.as_raw() else {
            anyhow::bail!("Win32 window required")
        };
        let module = win.hinstance.context("missing HINSTANCE")?;
        // SAFETY: load the Windows system loader only. The entry and window
        // both outlive the surface. Extension names have static storage.
        unsafe {
            let path =
                std::path::PathBuf::from(std::env::var_os("SystemRoot").context("SystemRoot")?)
                    .join("System32/vulkan-1.dll");
            let entry = Entry::load_from(path)?;
            let info = vk::ApplicationInfo::default()
                .application_name(c"SoundCloud RS")
                .api_version(vk::API_VERSION_1_3);
            let names = [
                khr::surface::NAME.as_ptr(),
                khr::win32_surface::NAME.as_ptr(),
            ];
            let instance = entry.create_instance(
                &vk::InstanceCreateInfo::default()
                    .application_info(&info)
                    .enabled_extension_names(&names),
                None,
            )?;
            let ext = khr::surface::Instance::new(&entry, &instance);
            let win_ext = khr::win32_surface::Instance::new(&entry, &instance);
            let mut s = Self {
                _entry: entry,
                instance,
                ext,
                handle: vk::SurfaceKHR::null(),
            };
            s.handle = win_ext.create_win32_surface(
                &vk::Win32SurfaceCreateInfoKHR::default()
                    .hwnd(win.hwnd.get())
                    .hinstance(module.get()),
                None,
            )?;
            Ok(s)
        }
    }

    fn select(&self) -> Result<(vk::PhysicalDevice, u32, vk::SurfaceFormatKHR)> {
        // SAFETY: every physical device and family comes from this instance.
        unsafe {
            for gpu in self.instance.enumerate_physical_devices()? {
                if self
                    .instance
                    .get_physical_device_properties(gpu)
                    .api_version
                    < vk::API_VERSION_1_3
                {
                    continue;
                }
                let mut features = vk::PhysicalDeviceVulkan13Features::default();
                self.instance.get_physical_device_features2(
                    gpu,
                    &mut vk::PhysicalDeviceFeatures2::default().push_next(&mut features),
                );
                if features.dynamic_rendering == 0 {
                    continue;
                }
                let Some(format) = self
                    .ext
                    .get_physical_device_surface_formats(gpu, self.handle)?
                    .into_iter()
                    .find(|f| {
                        matches!(f.format, vk::Format::B8G8R8A8_UNORM | RGBA)
                            && f.color_space == vk::ColorSpaceKHR::SRGB_NONLINEAR
                    })
                else {
                    continue;
                };
                for (i, q) in self
                    .instance
                    .get_physical_device_queue_family_properties(gpu)
                    .iter()
                    .enumerate()
                {
                    if q.queue_flags.contains(vk::QueueFlags::GRAPHICS)
                        && self.ext.get_physical_device_surface_support(
                            gpu,
                            i as u32,
                            self.handle,
                        )?
                    {
                        return Ok((gpu, i as u32, format));
                    }
                }
            }
        }
        anyhow::bail!("Vulkan 1.3 dynamic rendering with Win32 presentation unavailable")
    }
}
impl Drop for Surface {
    fn drop(&mut self) {
        // SAFETY: Painter destroys its device and swapchain before Surface.
        unsafe {
            self.ext.destroy_surface(self.handle, None);
            self.instance.destroy_instance(None);
        }
    }
}

#[derive(Default)]
struct Texture {
    image: vk::Image,
    memory: vk::DeviceMemory,
    view: vk::ImageView,
    set: vk::DescriptorSet,
    size: [u32; 2],
}
#[derive(Default)]
struct Buffer {
    handle: vk::Buffer,
    memory: vk::DeviceMemory,
    capacity: usize,
}
struct Target {
    image: vk::Image,
    view: vk::ImageView,
    ready: vk::Semaphore,
}

pub struct Painter {
    surface: Surface,
    gpu: vk::PhysicalDevice,
    device: ash::Device,
    queue: vk::Queue,
    memory: vk::PhysicalDeviceMemoryProperties,
    swap: khr::swapchain::Device,
    format: vk::SurfaceFormatKHR,
    chain: vk::SwapchainKHR,
    extent: vk::Extent2D,
    targets: Vec<Target>,
    dirty: bool,
    pub(crate) mailbox: bool,
    pool: vk::CommandPool,
    cmd: vk::CommandBuffer,
    acquired: vk::Semaphore,
    fence: vk::Fence,
    sampler: vk::Sampler,
    sets: vk::DescriptorPool,
    layout: vk::DescriptorSetLayout,
    pipeline_layout: vk::PipelineLayout,
    pipeline: vk::Pipeline,
    textures: HashMap<TextureId, Texture>,
    retired: Vec<Texture>,
    buffer: Buffer,
    pending: egui::TexturesDelta,
    bytes: Vec<u8>,
}
impl Painter {
    pub fn new(window: &Window) -> Result<Self> {
        let surface = Surface::new(window)?;
        #[cfg(feature = "playback-bench")]
        {
            crate::bench::sample("vk_surface");
        }
        let (gpu, family, format) = surface.select()?;
        #[cfg(feature = "playback-bench")]
        {
            crate::bench::sample("vk_select");
        }
        let queues = [vk::DeviceQueueCreateInfo::default()
            .queue_family_index(family)
            .queue_priorities(&[1.])];
        let extensions = [khr::swapchain::NAME.as_ptr()];
        let mut features = vk::PhysicalDeviceVulkan13Features::default().dynamic_rendering(true);
        // SAFETY: select checked support. Only this thread submits to the queue.
        unsafe {
            let device = surface.instance.create_device(
                gpu,
                &vk::DeviceCreateInfo::default()
                    .queue_create_infos(&queues)
                    .enabled_extension_names(&extensions)
                    .push_next(&mut features),
                None,
            )?;
            #[cfg(feature = "playback-bench")]
            {
                crate::bench::sample("vk_device");
            }
            let swap = khr::swapchain::Device::new(&surface.instance, &device);
            let memory = surface.instance.get_physical_device_memory_properties(gpu);
            let queue = device.get_device_queue(family, 0);
            let mut p = Self {
                surface,
                gpu,
                device,
                queue,
                swap,
                format,
                memory,
                chain: Default::default(),
                extent: Default::default(),
                targets: vec![],
                dirty: true,
                mailbox: false,
                pool: Default::default(),
                cmd: Default::default(),
                acquired: Default::default(),
                fence: Default::default(),
                sampler: Default::default(),
                sets: Default::default(),
                layout: Default::default(),
                pipeline_layout: Default::default(),
                pipeline: Default::default(),
                textures: HashMap::new(),
                retired: vec![],
                buffer: Buffer::default(),
                pending: Default::default(),
                bytes: Vec::new(),
            };
            let d = &p.device;
            p.pool = d.create_command_pool(
                &vk::CommandPoolCreateInfo::default().queue_family_index(family),
                None,
            )?;
            p.cmd = d.allocate_command_buffers(
                &vk::CommandBufferAllocateInfo::default()
                    .command_pool(p.pool)
                    .level(vk::CommandBufferLevel::PRIMARY)
                    .command_buffer_count(1),
            )?[0];
            p.fence = d.create_fence(
                &vk::FenceCreateInfo::default().flags(vk::FenceCreateFlags::SIGNALED),
                None,
            )?;
            p.acquired = d.create_semaphore(&Default::default(), None)?;
            let clamp = vk::SamplerAddressMode::CLAMP_TO_EDGE;
            p.sampler = d.create_sampler(
                &vk::SamplerCreateInfo::default()
                    .mag_filter(vk::Filter::LINEAR)
                    .min_filter(vk::Filter::LINEAR)
                    .address_mode_u(clamp)
                    .address_mode_v(clamp)
                    .address_mode_w(clamp),
                None,
            )?;
            let binding = |i, ty| {
                vk::DescriptorSetLayoutBinding::default()
                    .binding(i)
                    .descriptor_type(ty)
                    .descriptor_count(1)
                    .stage_flags(vk::ShaderStageFlags::FRAGMENT)
            };
            let types = [
                vk::DescriptorType::SAMPLED_IMAGE,
                vk::DescriptorType::SAMPLER,
            ];
            let bindings = [binding(0, types[0]), binding(1, types[1])];
            p.layout = d.create_descriptor_set_layout(
                &vk::DescriptorSetLayoutCreateInfo::default().bindings(&bindings),
                None,
            )?;
            let sizes = types.map(|ty| vk::DescriptorPoolSize {
                ty,
                descriptor_count: 512,
            });
            p.sets = d.create_descriptor_pool(
                &vk::DescriptorPoolCreateInfo::default()
                    .flags(vk::DescriptorPoolCreateFlags::FREE_DESCRIPTOR_SET)
                    .max_sets(512)
                    .pool_sizes(&sizes),
                None,
            )?;
            p.pipeline_layout = d.create_pipeline_layout(
                &vk::PipelineLayoutCreateInfo::default().set_layouts(&[p.layout]),
                None,
            )?;
            #[cfg(feature = "playback-bench")]
            {
                crate::bench::sample("vk_resources");
            }
            p.pipeline = p.pipeline()?;
            #[cfg(feature = "playback-bench")]
            {
                crate::bench::sample("vk_pipeline");
            }
            Ok(p)
        }
    }

    fn pipeline(&self) -> Result<vk::Pipeline> {
        let d = &self.device;
        let vs = ash::util::read_spv(&mut std::io::Cursor::new(include_bytes!(concat!(
            env!("OUT_DIR"),
            "/vs.spv"
        ))))?;
        let ps = ash::util::read_spv(&mut std::io::Cursor::new(include_bytes!(concat!(
            env!("OUT_DIR"),
            "/ps.spv"
        ))))?;
        // SAFETY: validated build-time shaders. All create-info references live
        // through the synchronous pipeline call. Modules are not needed afterwards.
        unsafe {
            let vertex =
                d.create_shader_module(&vk::ShaderModuleCreateInfo::default().code(&vs), None)?;
            let fragment = match d
                .create_shader_module(&vk::ShaderModuleCreateInfo::default().code(&ps), None)
            {
                Ok(f) => f,
                Err(e) => {
                    d.destroy_shader_module(vertex, None);
                    return Err(e.into());
                }
            };
            let stages = [
                vk::PipelineShaderStageCreateInfo::default()
                    .stage(vk::ShaderStageFlags::VERTEX)
                    .module(vertex)
                    .name(c"vs"),
                vk::PipelineShaderStageCreateInfo::default()
                    .stage(vk::ShaderStageFlags::FRAGMENT)
                    .module(fragment)
                    .name(c"ps"),
            ];
            let binding = [vk::VertexInputBindingDescription::default().stride(20)];
            let attrs = [vk::Format::R32G32_SFLOAT, vk::Format::R32G32_SFLOAT, RGBA]
                .into_iter()
                .enumerate()
                .map(|(i, f)| {
                    vk::VertexInputAttributeDescription::default()
                        .location(i as u32)
                        .format(f)
                        .offset(8 * i as u32)
                })
                .collect::<Vec<_>>();
            let input = vk::PipelineVertexInputStateCreateInfo::default()
                .vertex_binding_descriptions(&binding)
                .vertex_attribute_descriptions(&attrs);
            let assembly = vk::PipelineInputAssemblyStateCreateInfo::default()
                .topology(vk::PrimitiveTopology::TRIANGLE_LIST);
            let viewport = vk::PipelineViewportStateCreateInfo::default()
                .viewport_count(1)
                .scissor_count(1);
            let raster = vk::PipelineRasterizationStateCreateInfo::default().line_width(1.);
            let ms = vk::PipelineMultisampleStateCreateInfo::default()
                .rasterization_samples(vk::SampleCountFlags::TYPE_1);
            let attachments = [vk::PipelineColorBlendAttachmentState::default()
                .blend_enable(true)
                .src_color_blend_factor(vk::BlendFactor::ONE)
                .dst_color_blend_factor(vk::BlendFactor::ONE_MINUS_SRC_ALPHA)
                .src_alpha_blend_factor(vk::BlendFactor::ONE)
                .dst_alpha_blend_factor(vk::BlendFactor::ONE_MINUS_SRC_ALPHA)
                .color_write_mask(vk::ColorComponentFlags::RGBA)];
            let blend = vk::PipelineColorBlendStateCreateInfo::default().attachments(&attachments);
            let dynamic = vk::PipelineDynamicStateCreateInfo::default()
                .dynamic_states(&[vk::DynamicState::VIEWPORT, vk::DynamicState::SCISSOR]);
            let mut render = vk::PipelineRenderingCreateInfo::default()
                .color_attachment_formats(std::slice::from_ref(&self.format.format));
            let info = vk::GraphicsPipelineCreateInfo::default()
                .stages(&stages)
                .vertex_input_state(&input)
                .input_assembly_state(&assembly)
                .viewport_state(&viewport)
                .rasterization_state(&raster)
                .multisample_state(&ms)
                .color_blend_state(&blend)
                .dynamic_state(&dynamic)
                .layout(self.pipeline_layout)
                .push_next(&mut render);
            let result = d.create_graphics_pipelines(vk::PipelineCache::null(), &[info], None);
            d.destroy_shader_module(fragment, None);
            d.destroy_shader_module(vertex, None);
            match result {
                Ok(p) => Ok(p[0]),
                Err((partial, e)) => {
                    for handle in partial {
                        d.destroy_pipeline(handle, None)
                    }
                    Err(e.into())
                }
            }
        }
    }

    fn view(&self, image: vk::Image, format: vk::Format) -> Result<vk::ImageView> {
        // SAFETY: all source images are single-layer, single-level color images.
        Ok(unsafe {
            self.device.create_image_view(
                &vk::ImageViewCreateInfo::default()
                    .image(image)
                    .view_type(vk::ImageViewType::TYPE_2D)
                    .format(format)
                    .subresource_range(COLOR),
                None,
            )?
        })
    }

    fn release_targets(&mut self) {
        // SAFETY: device is idle during resize and teardown.
        unsafe {
            for t in self.targets.drain(..) {
                self.device.destroy_image_view(t.view, None);
                self.device.destroy_semaphore(t.ready, None);
            }
            self.swap.destroy_swapchain(self.chain, None);
            self.chain = vk::SwapchainKHR::null();
        }
    }

    fn resize(&mut self, size: [u32; 2]) -> Result<bool> {
        let surface = self.surface.handle;
        // SAFETY: wait until presentation and all commands complete before replacing targets.
        unsafe {
            let caps = self
                .surface
                .ext
                .get_physical_device_surface_capabilities(self.gpu, surface)?;
            let extent = if caps.current_extent.width == u32::MAX {
                vk::Extent2D {
                    width: size[0].clamp(caps.min_image_extent.width, caps.max_image_extent.width),
                    height: size[1]
                        .clamp(caps.min_image_extent.height, caps.max_image_extent.height),
                }
            } else {
                caps.current_extent
            };
            if extent.width == 0 || extent.height == 0 {
                return Ok(false);
            }
            let mut count = caps.min_image_count.max(2);
            if caps.max_image_count > 0 {
                count = count.min(caps.max_image_count);
            }
            let mut mode = vk::PresentModeKHR::FIFO;
            if cfg!(feature = "vulkan-mailbox")
                && self
                    .surface
                    .ext
                    .get_physical_device_surface_present_modes(self.gpu, surface)?
                    .contains(&vk::PresentModeKHR::MAILBOX)
            {
                mode = vk::PresentModeKHR::MAILBOX;
            }
            #[cfg(feature = "playback-bench")]
            let mode = {
                let requested = match std::env::var("SC_BENCH_PRESENT").as_deref() {
                    Ok("mailbox") => vk::PresentModeKHR::MAILBOX,
                    Ok("immediate") => vk::PresentModeKHR::IMMEDIATE,
                    Ok("relaxed") => vk::PresentModeKHR::FIFO_RELAXED,
                    _ => mode,
                };
                ensure!(
                    self.surface
                        .ext
                        .get_physical_device_surface_present_modes(self.gpu, surface)?
                        .contains(&requested),
                    "Unsupported presentation mode"
                );
                requested
            };
            let desc = vk::SwapchainCreateInfoKHR::default()
                .surface(surface)
                .min_image_count(count)
                .image_format(self.format.format)
                .image_color_space(self.format.color_space)
                .image_extent(extent)
                .image_array_layers(1)
                .image_usage(vk::ImageUsageFlags::COLOR_ATTACHMENT)
                .pre_transform(caps.current_transform)
                .composite_alpha(vk::CompositeAlphaFlagsKHR::OPAQUE)
                .present_mode(mode)
                .clipped(true);
            self.device.device_wait_idle()?;
            self.release_targets();
            self.chain = self.swap.create_swapchain(&desc, None)?;
            #[cfg(feature = "playback-bench")]
            {
                crate::bench::sample("vk_swapchain");
            }
            for image in self.swap.get_swapchain_images(self.chain)? {
                self.targets.push(Target {
                    image,
                    view: self.view(image, self.format.format)?,
                    ready: Default::default(),
                });
                self.targets.last_mut().unwrap().ready =
                    self.device.create_semaphore(&Default::default(), None)?;
            }
            #[cfg(feature = "playback-bench")]
            crate::bench::sample(&format!(
                "vk_targets_{}_{}x{}",
                self.targets.len(),
                extent.width,
                extent.height
            ));
            self.extent = extent;
            self.mailbox = mode == vk::PresentModeKHR::MAILBOX;
            self.dirty = false;
            Ok(true)
        }
    }

    fn allocate(
        &self,
        req: vk::MemoryRequirements,
        flags: vk::MemoryPropertyFlags,
    ) -> Result<vk::DeviceMemory> {
        let index = (0..self.memory.memory_type_count)
            .find(|&i| {
                req.memory_type_bits & (1 << i) != 0
                    && self.memory.memory_types[i as usize]
                        .property_flags
                        .contains(flags)
            })
            .context("Vulkan memory type")?;
        // SAFETY: index and size are selected from this resource's requirements.
        Ok(unsafe {
            self.device.allocate_memory(
                &vk::MemoryAllocateInfo::default()
                    .allocation_size(req.size)
                    .memory_type_index(index),
                None,
            )?
        })
    }

    fn release_buffer(&mut self) {
        // SAFETY: called after the frame fence or at shutdown.
        let old = std::mem::take(&mut self.buffer);
        unsafe {
            self.device.destroy_buffer(old.handle, None);
            self.device.free_memory(old.memory, None);
        }
    }

    fn reserve(&mut self, needed: usize) -> Result<()> {
        // SAFETY: a single fenced buffer is reused. Coherent host memory requires
        // no explicit flush. Its mapped range covers exactly the source bytes.
        unsafe {
            if self.buffer.capacity < needed {
                self.release_buffer();
                let capacity = needed
                    .checked_next_power_of_two()
                    .context("upload too large")?;
                let usage = vk::BufferUsageFlags::TRANSFER_SRC
                    | vk::BufferUsageFlags::INDEX_BUFFER
                    | vk::BufferUsageFlags::VERTEX_BUFFER;
                self.buffer.handle = self.device.create_buffer(
                    &vk::BufferCreateInfo::default()
                        .size(capacity as u64)
                        .usage(usage),
                    None,
                )?;
                self.buffer.memory = self.allocate(
                    self.device
                        .get_buffer_memory_requirements(self.buffer.handle),
                    vk::MemoryPropertyFlags::HOST_VISIBLE | vk::MemoryPropertyFlags::HOST_COHERENT,
                )?;
                self.device
                    .bind_buffer_memory(self.buffer.handle, self.buffer.memory, 0)?;
                self.buffer.capacity = capacity;
                #[cfg(feature = "playback-bench")]
                crate::bench::sample(&format!("vk_upload_{capacity}"));
            }
        }
        Ok(())
    }
    fn upload(&self, bytes: &[u8]) -> Result<()> {
        if bytes.is_empty() {
            return Ok(());
        }
        ensure!(bytes.len() <= self.buffer.capacity);
        // SAFETY: the previous submit is fenced, memory is coherent and bound.
        unsafe {
            let ptr = self.device.map_memory(
                self.buffer.memory,
                0,
                bytes.len() as u64,
                vk::MemoryMapFlags::empty(),
            )?;
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), ptr.cast(), bytes.len());
            self.device.unmap_memory(self.buffer.memory);
        }
        Ok(())
    }

    fn release_texture(&self, t: Texture) {
        // SAFETY: only retired textures or partially constructed resources.
        unsafe {
            if t.set != vk::DescriptorSet::null() {
                let _ = self.device.free_descriptor_sets(self.sets, &[t.set]);
            }
            self.device.destroy_image_view(t.view, None);
            self.device.destroy_image(t.image, None);
            self.device.free_memory(t.memory, None);
        }
    }

    fn create_texture(&self, size: [u32; 2]) -> Result<Texture> {
        let d = &self.device;
        let mut t = Texture {
            size,
            ..Default::default()
        };
        // SAFETY: the image, its memory and descriptor share one lifetime.
        // On any initialization error, unwind only the handles already created.
        let result = (|| -> Result<()> {
            unsafe {
                let extent = vk::Extent3D {
                    width: size[0],
                    height: size[1],
                    depth: 1,
                };
                let desc = vk::ImageCreateInfo::default()
                    .image_type(vk::ImageType::TYPE_2D)
                    .format(RGBA)
                    .extent(extent)
                    .mip_levels(1)
                    .array_layers(1)
                    .samples(vk::SampleCountFlags::TYPE_1)
                    .usage(vk::ImageUsageFlags::TRANSFER_DST | vk::ImageUsageFlags::SAMPLED);
                t.image = d.create_image(&desc, None)?;
                t.memory = self.allocate(
                    d.get_image_memory_requirements(t.image),
                    vk::MemoryPropertyFlags::DEVICE_LOCAL,
                )?;
                d.bind_image_memory(t.image, t.memory, 0)?;
                t.view = self.view(t.image, RGBA)?;
                t.set = d.allocate_descriptor_sets(
                    &vk::DescriptorSetAllocateInfo::default()
                        .descriptor_pool(self.sets)
                        .set_layouts(&[self.layout]),
                )?[0];
                let image = [vk::DescriptorImageInfo::default()
                    .image_view(t.view)
                    .image_layout(vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL)];
                let sampler = [vk::DescriptorImageInfo::default().sampler(self.sampler)];
                d.update_descriptor_sets(
                    &[
                        vk::WriteDescriptorSet::default()
                            .dst_set(t.set)
                            .dst_binding(0)
                            .descriptor_type(vk::DescriptorType::SAMPLED_IMAGE)
                            .image_info(&image),
                        vk::WriteDescriptorSet::default()
                            .dst_set(t.set)
                            .dst_binding(1)
                            .descriptor_type(vk::DescriptorType::SAMPLER)
                            .image_info(&sampler),
                    ],
                    &[],
                );
                Ok(())
            }
        })();
        match result {
            Ok(()) => Ok(t),
            Err(e) => {
                self.release_texture(t);
                Err(e)
            }
        }
    }

    fn transition(&self, image: vk::Image, old: vk::ImageLayout, new: vk::ImageLayout) {
        use vk::{AccessFlags as A, ImageLayout as L, PipelineStageFlags as S};
        let scope = |l| match l {
            L::TRANSFER_DST_OPTIMAL => (S::TRANSFER, A::TRANSFER_WRITE),
            L::SHADER_READ_ONLY_OPTIMAL => (S::FRAGMENT_SHADER, A::SHADER_READ),
            L::COLOR_ATTACHMENT_OPTIMAL => (S::COLOR_ATTACHMENT_OUTPUT, A::COLOR_ATTACHMENT_WRITE),
            L::PRESENT_SRC_KHR => (S::BOTTOM_OF_PIPE, A::empty()),
            _ => (S::TOP_OF_PIPE, A::empty()),
        };
        let (src, read) = scope(old);
        let (dst, write) = scope(new);
        let barrier = vk::ImageMemoryBarrier::default()
            .image(image)
            .subresource_range(COLOR)
            .old_layout(old)
            .new_layout(new)
            .src_access_mask(read)
            .dst_access_mask(write)
            .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
            .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED);
        // SAFETY: one graphics/present family. Only used outside rendering.
        unsafe {
            self.device.cmd_pipeline_barrier(
                self.cmd,
                src,
                dst,
                vk::DependencyFlags::empty(),
                &[],
                &[],
                &[barrier],
            );
        }
    }

    fn texture(
        &mut self,
        id: TextureId,
        update: egui::epaint::ImageDelta,
        bytes: &mut Vec<u8>,
    ) -> Result<()> {
        use vk::ImageLayout as L;
        let ImageData::Color(img) = update.image;
        let [w, h] = img.size;
        ensure!(w > 0 && h > 0 && w <= 16384 && h <= 16384 && img.pixels.len() == w * h);
        let [x, y] = update.pos.unwrap_or_default();
        let old = if update.pos.is_none() {
            let next = self.create_texture([w as u32, h as u32])?;
            if let Some(t) = self.textures.insert(id, next) {
                self.retired.push(t);
            }
            L::UNDEFINED
        } else {
            L::SHADER_READ_ONLY_OPTIMAL
        };
        let t = self.textures.get(&id).context("missing atlas")?;
        ensure!(
            x.saturating_add(w) <= t.size[0] as usize && y.saturating_add(h) <= t.size[1] as usize
        );
        let region = vk::BufferImageCopy::default()
            .buffer_offset(bytes.len() as u64)
            .image_subresource(
                vk::ImageSubresourceLayers::default()
                    .aspect_mask(vk::ImageAspectFlags::COLOR)
                    .layer_count(1),
            )
            .image_offset(vk::Offset3D {
                x: x as _,
                y: y as _,
                z: 0,
            })
            .image_extent(vk::Extent3D {
                width: w as _,
                height: h as _,
                depth: 1,
            });
        for px in &img.pixels {
            bytes.extend_from_slice(&px.to_array());
        }
        self.transition(t.image, old, L::TRANSFER_DST_OPTIMAL);
        // SAFETY: buffer was sized for all pixels, offsets are multiples of four.
        unsafe {
            self.device.cmd_copy_buffer_to_image(
                self.cmd,
                self.buffer.handle,
                t.image,
                L::TRANSFER_DST_OPTIMAL,
                &[region],
            );
        }
        self.transition(
            t.image,
            L::TRANSFER_DST_OPTIMAL,
            L::SHADER_READ_ONLY_OPTIMAL,
        );
        Ok(())
    }

    fn record(&mut self, index: usize, ppp: f32, jobs: &[ClippedPrimitive]) -> Result<()> {
        use vk::ImageLayout as L;
        let mut bytes = std::mem::take(&mut self.bytes);
        bytes.clear();
        let [w, h] = [self.extent.width as f32, self.extent.height as f32];
        for job in jobs {
            let Primitive::Mesh(mesh) = &job.primitive else {
                anyhow::bail!("unsupported paint callback")
            };
            for v in &mesh.vertices {
                for f in [
                    v.pos.x * (2. * ppp / w) - 1.,
                    1. - v.pos.y * (2. * ppp / h),
                    v.uv.x,
                    v.uv.y,
                ] {
                    bytes.extend_from_slice(&f.to_ne_bytes());
                }
                bytes.extend_from_slice(&v.color.to_array());
            }
        }
        let offset = bytes.len();
        for job in jobs {
            if let Primitive::Mesh(mesh) = &job.primitive {
                for i in &mesh.indices {
                    bytes.extend_from_slice(&i.to_ne_bytes());
                }
            }
        }
        let draw = bytes.len() > offset;
        let required = self
            .pending
            .set
            .values()
            .flatten()
            .try_fold(bytes.len(), |sum, delta| {
                let ImageData::Color(img) = &delta.image;
                sum.checked_add(img.pixels.len().checked_mul(4)?)
            })
            .context("upload overflow")?;
        self.reserve(required)?;
        let cmd = self.cmd;
        // SAFETY: the command pool is reset after its previous fence.
        unsafe {
            self.device
                .reset_command_pool(self.pool, vk::CommandPoolResetFlags::empty())?;
            self.device.begin_command_buffer(
                cmd,
                &vk::CommandBufferBeginInfo::default()
                    .flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT),
            )?;
        }
        for (id, updates) in std::mem::take(&mut self.pending.set) {
            for update in updates {
                self.texture(id, update, &mut bytes)?;
            }
        }
        self.upload(&bytes)?;
        if bytes.capacity() <= 1024 * 1024 {
            self.bytes = bytes;
        }
        let target = &self.targets[index];
        self.transition(target.image, L::UNDEFINED, L::COLOR_ATTACHMENT_OPTIMAL);
        let attachment = [vk::RenderingAttachmentInfo::default()
            .image_view(target.view)
            .image_layout(L::COLOR_ATTACHMENT_OPTIMAL)
            .load_op(vk::AttachmentLoadOp::CLEAR)
            .store_op(vk::AttachmentStoreOp::STORE)
            .clear_value(vk::ClearValue {
                color: vk::ClearColorValue {
                    float32: [0., 0., 0., 1.],
                },
            })];
        let info = vk::RenderingInfo::default()
            .render_area(vk::Rect2D::default().extent(self.extent))
            .layer_count(1)
            .color_attachments(&attachment);
        let d = &self.device;
        // SAFETY: each mesh references its own packed vertex/index range.
        // Descriptor sets remain alive at least until this submission completes.
        unsafe {
            d.cmd_begin_rendering(cmd, &info);
            if draw {
                d.cmd_bind_pipeline(cmd, vk::PipelineBindPoint::GRAPHICS, self.pipeline);
                d.cmd_set_viewport(
                    cmd,
                    0,
                    &[vk::Viewport::default().width(w).height(h).max_depth(1.)],
                );
                d.cmd_bind_vertex_buffers(cmd, 0, &[self.buffer.handle], &[0]);
                d.cmd_bind_index_buffer(
                    cmd,
                    self.buffer.handle,
                    offset as u64,
                    vk::IndexType::UINT32,
                );
                let (mut base, mut start) = (0, 0);
                for job in jobs {
                    let Primitive::Mesh(mesh) = &job.primitive else {
                        continue;
                    };
                    let rect = job.clip_rect;
                    let x = |n: f32| (ppp * n).round().clamp(0., w) as i32;
                    let y = |n: f32| (ppp * n).round().clamp(0., h) as i32;
                    let (left, top) = (x(rect.left()), y(rect.top()));
                    let (width, height) = (x(rect.right()) - left, y(rect.bottom()) - top);
                    if width > 0 && height > 0 && !mesh.indices.is_empty() {
                        let set = self
                            .textures
                            .get(&mesh.texture_id)
                            .context("texture missing")?
                            .set;
                        let scissor = vk::Rect2D {
                            offset: vk::Offset2D { x: left, y: top },
                            extent: vk::Extent2D {
                                width: width as _,
                                height: height as _,
                            },
                        };
                        d.cmd_set_scissor(cmd, 0, &[scissor]);
                        d.cmd_bind_descriptor_sets(
                            cmd,
                            vk::PipelineBindPoint::GRAPHICS,
                            self.pipeline_layout,
                            0,
                            &[set],
                            &[],
                        );
                        d.cmd_draw_indexed(cmd, mesh.indices.len() as _, 1, start, base, 0);
                    }
                    base += mesh.vertices.len() as i32;
                    start += mesh.indices.len() as u32;
                }
            }
            d.cmd_end_rendering(cmd);
            self.transition(
                target.image,
                L::COLOR_ATTACHMENT_OPTIMAL,
                L::PRESENT_SRC_KHR,
            );
            d.end_command_buffer(cmd)?;
        }
        for id in self.pending.free.drain() {
            if let Some(t) = self.textures.remove(&id) {
                self.retired.push(t);
            }
        }
        Ok(())
    }

    /// True asks winit for another frame after a surface change.
    pub fn draw(
        &mut self,
        size: [u32; 2],
        ppp: f32,
        jobs: &[ClippedPrimitive],
        delta: egui::TexturesDelta,
    ) -> Result<bool> {
        #[cfg(feature = "playback-bench")]
        let first = self.chain == vk::SwapchainKHR::null();
        self.pending.append(delta);
        if size.contains(&0) {
            return Ok(false);
        }
        // SAFETY: completion of this fence permits reuse of the upload memory,
        // command pool and acquire semaphore. Present waits on a semaphore tied
        // to the acquired image, never on a reused per-frame semaphore.
        unsafe {
            self.device.wait_for_fences(&[self.fence], true, u64::MAX)?;
            while let Some(t) = self.retired.pop() {
                self.release_texture(t);
            }
            if (self.dirty || size != [self.extent.width, self.extent.height])
                && !self.resize(size)?
            {
                return Ok(false);
            }
            let (index, suboptimal) = match self.swap.acquire_next_image(
                self.chain,
                u64::MAX,
                self.acquired,
                vk::Fence::null(),
            ) {
                Ok(result) => result,
                Err(vk::Result::ERROR_OUT_OF_DATE_KHR) => {
                    self.dirty = true;
                    return Ok(true);
                }
                Err(e) => return Err(e.into()),
            };
            #[cfg(feature = "playback-bench")]
            if first {
                crate::bench::sample("vk_acquired");
            }
            self.record(index as usize, ppp, jobs)?;
            #[cfg(feature = "playback-bench")]
            if first {
                crate::bench::sample("vk_record");
            }
            let ready = [self.targets[index as usize].ready];
            let submit = vk::SubmitInfo::default()
                .wait_semaphores(std::slice::from_ref(&self.acquired))
                // Include the initial UNDEFINED transition in the acquire wait.
                .wait_dst_stage_mask(&[vk::PipelineStageFlags::ALL_COMMANDS])
                .command_buffers(std::slice::from_ref(&self.cmd))
                .signal_semaphores(&ready);
            self.device.reset_fences(&[self.fence])?;
            self.device
                .queue_submit(self.queue, &[submit], self.fence)?;
            #[cfg(feature = "playback-bench")]
            if first {
                crate::bench::sample("vk_submit");
            }
            let present = vk::PresentInfoKHR::default()
                .wait_semaphores(&ready)
                .swapchains(std::slice::from_ref(&self.chain))
                .image_indices(std::slice::from_ref(&index));
            self.dirty = match self.swap.queue_present(self.queue, &present) {
                Ok(changed) => changed || suboptimal,
                Err(vk::Result::ERROR_OUT_OF_DATE_KHR) => true,
                Err(e) => return Err(e.into()),
            };
            #[cfg(feature = "playback-bench")]
            if first {
                crate::bench::sample("vk_presented");
            }
            Ok(self.dirty)
        }
    }
}

impl Drop for Painter {
    fn drop(&mut self) {
        self.pending.clear();
        // SAFETY: destroy children in dependency order, including partial setup.
        // Vulkan destroy calls accept null handles.
        unsafe {
            let _ = self.device.device_wait_idle();
            self.device.destroy_command_pool(self.pool, None);
            self.release_targets();
            self.release_buffer();
            for (_, t) in std::mem::take(&mut self.textures) {
                self.release_texture(t);
            }
            while let Some(t) = self.retired.pop() {
                self.release_texture(t);
            }
            let d = &self.device;
            d.destroy_pipeline(self.pipeline, None);
            d.destroy_pipeline_layout(self.pipeline_layout, None);
            d.destroy_descriptor_pool(self.sets, None);
            d.destroy_descriptor_set_layout(self.layout, None);
            d.destroy_sampler(self.sampler, None);
            d.destroy_semaphore(self.acquired, None);
            d.destroy_fence(self.fence, None);
            d.destroy_device(None);
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn embedded_shader_stages_have_spirv_headers() {
        let files: [&[u8]; 2] = [
            include_bytes!(concat!(env!("OUT_DIR"), "/vs.spv")),
            include_bytes!(concat!(env!("OUT_DIR"), "/ps.spv")),
        ];
        assert_ne!(files[0], files[1]);
        for bytes in files {
            let words = ash::util::read_spv(&mut std::io::Cursor::new(bytes)).unwrap();
            assert!(words.len() > 5);
            assert_eq!(words[0], 0x07230203);
        }
    }
}
