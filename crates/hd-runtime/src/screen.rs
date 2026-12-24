//! Brings pictures into the window with the graphics card. Source of the
//! calls: docs.rs/wgpu.

use egui::{ClippedPrimitive, TexturesDelta};
use egui_wgpu::{Renderer, RendererOptions, ScreenDescriptor};
use hd_runtime::gpu::{self, Large, Painter};
use hd_runtime::video::Shown;
use std::sync::{Arc, Mutex};
use wgpu::*;
use winit::window::Window;

/// Where a picture lies in the window, in pixels of the window.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Place {
    pub left : f32,
    pub top : f32,
    /// How many times larger than the picture.
    pub scale : f32,
}

/// The largest place with the right shape, in the middle of the window.
pub fn place(picture : (u32, u32), window : (u32, u32)) -> Place {
    let factor = |window : u32, picture : u32| window as f32 / picture as f32;
    let scale = factor(window.0, picture.0).min(factor(window.1, picture.1));
    let border = |window : u32, picture : u32| ((window as f32 - picture as f32 * scale) / 2.0).floor();
    Place { left : border(window.0, picture.0), top : border(window.1, picture.1), scale }
}

/// A picture of the menu.
pub struct Drawing {
    pub shapes : Vec<ClippedPrimitive>,
    /// Pictures that the shapes use, like the letters: what is new and what is
    /// not needed anymore.
    pub textures : TexturesDelta,
    pub pixels_per_point : f32,
}

pub struct Screen {
    surface : Surface<'static>,
    config : SurfaceConfiguration,
    device : Device,
    queue : Queue,
    pipeline : RenderPipeline,
    picture : Texture,
    /// The large pictures that the parts of `picture` are in.
    large : Texture,
    sampler : Sampler,
    /// What the shader has to know besides the pictures.
    settings : Buffer,
    menu : Renderer,
    shared : Arc<Mutex<Large>>,
}

/// Larger pictures than this would be more work than one can see.
const LARGEST_SCALE : u32 = 8;

impl Screen {
    /// For pictures of `size`. The painter draws the 3D scenes with the same
    /// graphics card, so that the window can use its pictures.
    pub fn new(window : Arc<Window>, size : (u32, u32)) -> Result<(Screen, Painter), String> {
        let window_size = window.inner_size();
        let instance = Instance::new(InstanceDescriptor::new_without_display_handle());
        let surface = instance.create_surface(window).map_err(|e| e.to_string())?;
        let (adapter, device, queue) = gpu::open(&instance, Some(&surface))?;

        let (width, height) = (window_size.width.max(1), window_size.height.max(1));
        let mut config = surface.get_default_config(&adapter, width, height).ok_or(hd_runtime::say!("ekran kartı pencereye çizemiyor", "the graphics card cannot draw in the window"))?;
        // The colors of the game go to the window as they are
        let formats = surface.get_capabilities(&adapter).formats;
        config.format = formats.into_iter().find(|format| !format.is_srgb()).unwrap_or(config.format);
        // In step with the monitor, and never more than one picture ahead
        config.present_mode = PresentMode::AutoVsync;
        config.desired_maximum_frame_latency = 1;
        surface.configure(&device, &config);

        // The four numbers of a `Shown`
        let picture = texture(&device, TextureFormat::Rgba32Uint, size, TextureUsages::COPY_DST);
        let pipeline = pipeline(&device, config.format);
        let sampler = device.create_sampler(&SamplerDescriptor {
            mag_filter : FilterMode::Linear,
            min_filter : FilterMode::Linear,
            ..Default::default()
        });
        let settings = device.create_buffer(&BufferDescriptor {
            label : None,
            size : 4,
            usage : BufferUsages::UNIFORM | BufferUsages::COPY_DST,
            mapped_at_creation : false,
        });
        let large = texture(&device, TextureFormat::Rgba8Unorm, (1, 1), TextureUsages::empty());
        let shared = Arc::new(Mutex::new(Large::default()));
        let painter = Painter::new(device.clone(), queue.clone(), shared.clone());
        let menu = Renderer::new(&device, config.format, RendererOptions::default());
        let screen = Screen { surface, config, device, queue, pipeline, picture, large, sampler, settings, menu, shared };
        screen.tell_scale();
        Ok((screen, painter))
    }

    /// The large pictures have at least as many pixels as the window.
    fn tell_scale(&self) {
        let scale = self.place().scale.ceil() as u32;
        self.shared.lock().unwrap().scale = scale.clamp(1, LARGEST_SCALE);
    }

    /// Whether pixels are mixed or stay squares.
    pub fn set_soft(&self, soft : bool) {
        self.shared.lock().unwrap().soft = soft;
        self.queue.write_buffer(&self.settings, 0, &(soft as u32).to_le_bytes());
    }

    /// The window has another size now. It is 0 while the window is minimized.
    pub fn resize(&mut self, width : u32, height : u32) {
        if width > 0 && height > 0 {
            (self.config.width, self.config.height) = (width, height);
            self.surface.configure(&self.device, &self.config);
            self.tell_scale();
        }
    }

    pub fn place(&self) -> Place {
        place((self.picture.width(), self.picture.height()), (self.config.width, self.config.height))
    }

    /// Replaces the picture.
    pub fn load(&mut self, picture : &[Shown]) {
        // They are new ones after the size of the window has changed
        if let Some(large) = &self.shared.lock().unwrap().pictures {
            self.large = large.clone();
        }
        let numbers = picture.iter().flat_map(|pixel| [pixel.color, pixel.origin.rest, pixel.origin.parts[0].0, pixel.origin.parts[1].0]);
        let bytes : Vec<u8> = numbers.flat_map(u32::to_le_bytes).collect();
        let rows = TexelCopyBufferLayout { offset : 0, bytes_per_row : Some(self.picture.width() * 16), rows_per_image : None };
        self.queue.write_texture(self.picture.as_image_copy(), &bytes, rows, self.picture.size());
    }

    /// Draws the picture into the window, and the menu over it. Waits for the
    /// monitor if it is behind.
    pub fn show(&mut self, menu : Option<Drawing>) -> Result<(), String> {
        let Some(mut menu) = menu else { return self.draw(None) };
        // The next drawings count on these, also if nobody can see this one
        for (id, changes) in menu.textures.set.drain() {
            changes.iter().for_each(|change| self.menu.update_texture(&self.device, &self.queue, id, change));
        }
        let result = self.draw(Some(&menu));
        menu.textures.free.drain().for_each(|id| self.menu.free_texture(&id));
        result
    }

    fn draw(&mut self, menu : Option<&Drawing>) -> Result<(), String> {
        use CurrentSurfaceTexture::*;
        let target = match self.surface.get_current_texture() {
            Success(target) | Suboptimal(target) => target,
            // Nobody can see the window, or it has just changed: the next
            // picture comes soon
            Timeout | Occluded => return Ok(()),
            Outdated => {
                self.surface.configure(&self.device, &self.config);
                return Ok(());
            }
            Lost | Validation => return Err(hd_runtime::say!("ekran kartıyla bağlantı koptu", "the graphics card is gone")),
        };
        let view = target.texture.create_view(&Default::default());
        let bindings = self.bindings();
        let mut encoder = self.device.create_command_encoder(&Default::default());
        let size_in_pixels = [self.config.width, self.config.height];
        let menu = menu.map(|menu| (&menu.shapes, ScreenDescriptor { size_in_pixels, pixels_per_point : menu.pixels_per_point }));
        if let Some((shapes, size)) = &menu {
            // It only has commands of its own for shapes that we do not use
            self.menu.update_buffers(&self.device, &self.queue, &mut encoder, shapes, size);
        }
        let mut pass = encoder.begin_render_pass(&RenderPassDescriptor {
            color_attachments : &[Some(RenderPassColorAttachment {
                view : &view,
                depth_slice : None,
                resolve_target : None,
                ops : Operations { load : LoadOp::Clear(Color::BLACK), store : StoreOp::Store },
            })],
            ..Default::default()
        });
        let Place { left, top, scale } = self.place();
        let size = |pixels : u32| pixels as f32 * scale;
        pass.set_viewport(left, top, size(self.picture.width()), size(self.picture.height()), 0.0, 1.0);
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &bindings, &[]);
        pass.draw(0..4, 0..1);
        // Ends the pass when it is dropped
        let mut pass = pass.forget_lifetime();
        if let Some((shapes, size)) = &menu {
            self.menu.render(&mut pass, shapes, size);
        }
        drop(pass);
        self.queue.submit([encoder.finish()]);
        self.queue.present(target);
        Ok(())
    }

    /// What the shader reads.
    fn bindings(&self) -> BindGroup {
        let large = self.large.create_view(&TextureViewDescriptor { dimension : Some(TextureViewDimension::D2Array), ..Default::default() });
        self.device.create_bind_group(&BindGroupDescriptor {
            label : None,
            layout : &self.pipeline.get_bind_group_layout(0),
            entries : &[
                BindGroupEntry { binding : 0, resource : BindingResource::TextureView(&self.picture.create_view(&Default::default())) },
                BindGroupEntry { binding : 1, resource : BindingResource::TextureView(&large) },
                BindGroupEntry { binding : 2, resource : BindingResource::Sampler(&self.sampler) },
                BindGroupEntry { binding : 3, resource : self.settings.as_entire_binding() },
            ],
        })
    }
}

/// A picture that a shader can read.
fn texture(device : &Device, format : TextureFormat, size : (u32, u32), usage : TextureUsages) -> Texture {
    device.create_texture(&TextureDescriptor {
        label : None,
        size : Extent3d { width : size.0, height : size.1, depth_or_array_layers : 1 },
        mip_level_count : 1,
        sample_count : 1,
        dimension : TextureDimension::D2,
        format,
        usage : TextureUsages::TEXTURE_BINDING | usage,
        view_formats : &[],
    })
}

/// Draws one rectangle with `screen.wgsl`.
fn pipeline(device : &Device, format : TextureFormat) -> RenderPipeline {
    let shader = gpu::shader(device, concat!(include_str!("edges.wgsl"), include_str!("screen.wgsl")));
    device.create_render_pipeline(&RenderPipelineDescriptor {
        label : None,
        layout : None, // as the shader says
        vertex : VertexState { module : &shader, entry_point : None, compilation_options : Default::default(), buffers : &[] },
        primitive : PrimitiveState { topology : PrimitiveTopology::TriangleStrip, ..Default::default() },
        depth_stencil : None,
        multisample : Default::default(),
        fragment : Some(FragmentState {
            module : &shader,
            entry_point : None,
            compilation_options : Default::default(),
            targets : &[Some(format.into())],
        }),
        multiview_mask : None,
        cache : None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The picture is as large as possible, keeps its shape and is in the
    /// middle.
    #[test]
    fn picture_fits_the_window() {
        assert_eq!(place((100, 50), (200, 100)), Place { left : 0.0, top : 0.0, scale : 2.0 });
        assert_eq!(place((100, 50), (350, 100)), Place { left : 75.0, top : 0.0, scale : 2.0 });
        assert_eq!(place((100, 50), (150, 200)), Place { left : 0.0, top : 62.0, scale : 1.5 });
    }
}
