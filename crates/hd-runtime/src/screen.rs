//! Brings pictures into the window with the graphics card. Source of the
//! calls: docs.rs/wgpu.

use std::sync::Arc;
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

pub struct Screen {
    surface : Surface<'static>,
    config : SurfaceConfiguration,
    device : Device,
    queue : Queue,
    pipeline : RenderPipeline,
    picture : Texture,
    bindings : BindGroup,
}

impl Screen {
    /// For pictures of `size`.
    pub fn new(window : Arc<Window>, size : (u32, u32)) -> Result<Screen, String> {
        let window_size = window.inner_size();
        let instance = Instance::new(InstanceDescriptor::new_without_display_handle());
        let surface = instance.create_surface(window).map_err(|e| e.to_string())?;
        // Of two graphics cards the one that saves the battery: this is little work
        let options = RequestAdapterOptions {
            power_preference : PowerPreference::LowPower,
            compatible_surface : Some(&surface),
            ..Default::default()
        };
        let adapter = pollster::block_on(instance.request_adapter(&options)).map_err(|e| e.to_string())?;
        let (device, queue) =
            pollster::block_on(adapter.request_device(&DeviceDescriptor::default())).map_err(|e| e.to_string())?;

        let (width, height) = (window_size.width.max(1), window_size.height.max(1));
        let mut config = surface.get_default_config(&adapter, width, height).ok_or("ekran kartı pencereye çizemiyor")?;
        // The colors of the game go to the window as they are
        let formats = surface.get_capabilities(&adapter).formats;
        config.format = formats.into_iter().find(|format| !format.has_srgb_suffix()).unwrap_or(config.format);
        // In step with the monitor, and never more than one picture ahead
        config.present_mode = PresentMode::AutoVsync;
        config.desired_maximum_frame_latency = 1;
        surface.configure(&device, &config);

        let picture = device.create_texture(&TextureDescriptor {
            label : None,
            size : Extent3d { width : size.0, height : size.1, depth_or_array_layers : 1 },
            mip_level_count : 1,
            sample_count : 1,
            dimension : TextureDimension::D2,
            format : TextureFormat::Bgra8Unorm,
            usage : TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST,
            view_formats : &[],
            texture_binding_view_dimension : None,
        });
        let pipeline = pipeline(&device, config.format);
        let sampler = device.create_sampler(&SamplerDescriptor {
            mag_filter : FilterMode::Linear,
            min_filter : FilterMode::Linear,
            ..Default::default()
        });
        let view = picture.create_view(&Default::default());
        let bindings = device.create_bind_group(&BindGroupDescriptor {
            label : None,
            layout : &pipeline.get_bind_group_layout(0),
            entries : &[
                BindGroupEntry { binding : 0, resource : BindingResource::TextureView(&view) },
                BindGroupEntry { binding : 1, resource : BindingResource::Sampler(&sampler) },
            ],
        });
        Ok(Screen { surface, config, device, queue, pipeline, picture, bindings })
    }

    /// The window has another size now. It is 0 while the window is minimized.
    pub fn resize(&mut self, width : u32, height : u32) {
        if width > 0 && height > 0 {
            (self.config.width, self.config.height) = (width, height);
            self.surface.configure(&self.device, &self.config);
        }
    }

    pub fn place(&self) -> Place {
        place((self.picture.width(), self.picture.height()), (self.config.width, self.config.height))
    }

    /// Replaces the picture; one 0x00RRGGBB value per pixel.
    pub fn load(&self, picture : &[u32]) {
        let bytes : Vec<u8> = picture.iter().flat_map(|pixel| pixel.to_le_bytes()).collect();
        let rows = TexelCopyBufferLayout { offset : 0, bytes_per_row : Some(self.picture.width() * 4), rows_per_image : None };
        self.queue.write_texture(self.picture.as_image_copy(), &bytes, rows, self.picture.size());
    }

    /// Draws the picture into the window. Waits for the monitor if it is
    /// behind.
    pub fn show(&self) -> Result<(), String> {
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
            Lost | Validation => return Err("ekran kartıyla bağlantı koptu".into()),
        };
        let view = target.texture.create_view(&Default::default());
        let mut encoder = self.device.create_command_encoder(&Default::default());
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
        pass.set_bind_group(0, &self.bindings, &[]);
        pass.draw(0..4, 0..1);
        drop(pass);
        self.queue.submit([encoder.finish()]);
        self.queue.present(target);
        Ok(())
    }
}

/// Draws one rectangle with `screen.wgsl`.
fn pipeline(device : &Device, format : TextureFormat) -> RenderPipeline {
    let shader = device.create_shader_module(include_wgsl!("screen.wgsl"));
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
