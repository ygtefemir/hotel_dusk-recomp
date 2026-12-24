//! Brings pictures into the window with the graphics card. Source of the
//! calls: docs.rs/wgpu.

use egui::{ClippedPrimitive, TexturesDelta};
use egui_wgpu::{Renderer, RendererOptions, ScreenDescriptor};
use hd_runtime::gpu::{self, Large, Painter, Spared};
use hd_runtime::letters::{CELL, SLOTS};
use hd_runtime::network::{self, Network, Work};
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
    /// Draws `enlarged`, then the window.
    pipelines : [RenderPipeline; 2],
    picture : Texture,
    /// The picture with smooth lines.
    enlarged : Texture,
    /// The colors of `picture`, for the networks.
    colors : Texture,
    /// The better one and the small one.
    networks : [Network; 2],
    /// What draws `colors` larger: each one takes the result of the one before.
    work : Vec<Work>,
    /// What `work` was made for: what is spared, and whether two are needed.
    work_for : Option<(Spared, bool)>,
    /// What is in `colors`, and whether `work` has drawn that already.
    drawn : Vec<u8>,
    is_drawn : bool,
    /// The large pictures that the parts of `picture` are in.
    large : Texture,
    /// Where the letters are in `picture`, and their colors.
    inks : Texture,
    /// The shapes of the letters, in rows of `IN_ROW`.
    shapes : Texture,
    sampler : Sampler,
    /// What the shader has to know besides the pictures.
    settings : Buffer,
    menu : Renderer,
    shared : Arc<Mutex<Large>>,
}

const ENLARGED : TextureFormat = TextureFormat::Rgba8Unorm;

/// How many letters are next to each other in `shapes`. The shader knows it, too.
const IN_ROW : usize = 32;

/// From this size on one network, which makes a picture twice as large, is not
/// enough.
const TWO_NETWORKS : f32 = 2.0;

/// Larger pictures than this would be more work than one can see.
const LARGEST_SCALE : u32 = 6;

/// Finding the lines of a picture is slow. From this size on the rest of the
/// way is only a mix, so that a larger monitor does not mean more work. A window
/// that fills a monitor of 1920x1080 is just below.
const LARGEST_ENLARGED : f32 = 4.5;

impl Screen {
    /// For pictures of `size`. The painter draws the 3D scenes with the same
    /// graphics card, so that the window can use its pictures.
    pub fn new(window : Arc<Window>, size : (u32, u32)) -> Result<(Screen, Painter), String> {
        let window_size = window.inner_size();
        let instance = gpu::instance();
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

        let [picture, inks, colors] = inputs(&device, size);
        let pipelines = [("enlarge", ENLARGED), ("show", config.format)].map(|(name, format)| pipeline(&device, name, format));
        let enlarged = texture(&device, ENLARGED, (1, 1), TextureUsages::RENDER_ATTACHMENT);
        let sampler = device.create_sampler(&SamplerDescriptor {
            mag_filter : FilterMode::Linear,
            min_filter : FilterMode::Linear,
            ..Default::default()
        });
        let settings = device.create_buffer(&BufferDescriptor {
            label : None,
            size : 8,
            usage : BufferUsages::UNIFORM | BufferUsages::COPY_DST,
            mapped_at_creation : false,
        });
        let large = texture(&device, TextureFormat::Rgba8Unorm, (1, 1), TextureUsages::empty());
        let networks = [network::LARGE, network::SMALL].map(|text| Network::new(&device, &queue, text));
        let shapes_size = ((IN_ROW * CELL) as u32, (SLOTS / IN_ROW * CELL) as u32);
        let shapes = texture(&device, TextureFormat::R8Unorm, shapes_size, TextureUsages::COPY_DST);
        let shared = Arc::new(Mutex::new(Large::default()));
        let painter = Painter::new(device.clone(), queue.clone(), shared.clone());
        let menu = Renderer::new(&device, config.format, RendererOptions::default());
        let (work, work_for, drawn, is_drawn) = (Vec::new(), None, Vec::new(), false);
        let mut screen = Screen {
            surface, config, device, queue, pipelines, picture, enlarged, colors, networks, work, work_for, drawn, is_drawn, large, inks, shapes, sampler,
            settings, menu, shared,
        };
        screen.follow_scale();
        Ok((screen, painter))
    }

    /// The large pictures have at least as many pixels as the window, and the
    /// enlarged one has the same, unless that would be too many.
    fn follow_scale(&mut self) {
        let scale = self.place().scale;
        self.shared.lock().unwrap().scale = (scale.ceil() as u32).clamp(1, LARGEST_SCALE);
        let size = self.size_at(scale.min(LARGEST_ENLARGED));
        self.enlarged = texture(&self.device, ENLARGED, size, TextureUsages::RENDER_ATTACHMENT);
    }

    /// The size of the picture when it is `scale` times as large.
    fn size_at(&self, scale : f32) -> (u32, u32) {
        let size = |pixels : u32| ((pixels as f32 * scale).round() as u32).max(1);
        (size(self.picture.width()), size(self.picture.height()))
    }

    /// What is drawn smoothly instead of with square pixels: the textures of 3D
    /// scenes, 2D pictures, and letters.
    pub fn set_smooth(&self, soft : bool, sharp : bool, text : bool) {
        let mut shared = self.shared.lock().unwrap();
        (shared.soft, shared.sharp, shared.text) = (soft, sharp, text);
    }

    /// The window has another size now. It is 0 while the window is minimized.
    pub fn resize(&mut self, width : u32, height : u32) {
        if width > 0 && height > 0 {
            (self.config.width, self.config.height) = (width, height);
            self.surface.configure(&self.device, &self.config);
            self.follow_scale();
        }
    }

    /// The next pictures have another size.
    pub fn resize_picture(&mut self, size : (u32, u32)) {
        if size != (self.picture.width(), self.picture.height()) {
            [self.picture, self.inks, self.colors] = inputs(&self.device, size);
            // The networks have to read the new one
            (self.work_for, self.drawn) = (None, Vec::new());
            self.follow_scale();
        }
    }

    pub fn place(&self) -> Place {
        place((self.picture.width(), self.picture.height()), (self.config.width, self.config.height))
    }

    /// Replaces the picture.
    pub fn load(&mut self, picture : &[Shown]) {
        let changed = {
            let mut shared = self.shared.lock().unwrap();
            // They are new ones after the size of the window has changed
            if let Some(large) = &shared.pictures {
                self.large = large.clone();
            }
            std::mem::take(&mut shared.letters.changed)
        };
        for (slot, distances) in changed {
            let origin = Origin3d { x : (slot % IN_ROW * CELL) as u32, y : (slot / IN_ROW * CELL) as u32, z : 0 };
            self.write(&self.shapes, origin, CELL as u32, &distances);
        }
        let numbers = |pixel : &Shown| [pixel.color, pixel.origin.rest, pixel.origin.parts[0].0, pixel.origin.parts[1].0];
        let bytes : Vec<u8> = picture.iter().flat_map(numbers).flat_map(u32::to_le_bytes).collect();
        self.write(&self.picture, Origin3d::ZERO, self.picture.width(), &bytes);
        let bytes : Vec<u8> = picture.iter().flat_map(|pixel| [pixel.origin.letter, pixel.origin.ink]).flat_map(u32::to_le_bytes).collect();
        self.write(&self.inks, Origin3d::ZERO, self.inks.width(), &bytes);
        let colors = picture.iter().flat_map(|pixel| {
            let [b, g, r, _] = pixel.color.to_le_bytes();
            [r, g, b, 255]
        });
        // Many pictures are the same as before, and need no work
        if !colors.clone().eq(self.drawn.iter().copied()) {
            self.drawn = colors.collect();
            self.write(&self.colors, Origin3d::ZERO, self.colors.width(), &self.drawn);
            self.is_drawn = false;
        }
    }

    /// Draws the colors of the picture larger with the networks, if that has
    /// not been done yet.
    fn draw_larger(&mut self, encoder : &mut CommandEncoder, spared : Spared) {
        let wanted = Some((spared, self.place().scale > TWO_NETWORKS));
        if self.work_for != wanted {
            let first = &self.networks[(spared != Spared::Nothing) as usize];
            self.work = vec![first.prepare(&self.device, &self.colors)];
            if self.place().scale > TWO_NETWORKS {
                // The lines are clear by now, so the small one is enough
                self.work.push(self.networks[1].prepare(&self.device, &self.work[0].result));
            }
            self.work_for = wanted;
            self.is_drawn = false;
        }
        if !self.is_drawn {
            self.work.iter().for_each(|work| work.run(encoder));
            self.is_drawn = true;
        }
    }

    /// Replaces a part of a picture that is `width` pixels wide and begins at `origin`.
    fn write(&self, texture : &Texture, origin : Origin3d, width : u32, bytes : &[u8]) {
        let row = width * texture.format().block_copy_size(None).unwrap();
        let rows = TexelCopyBufferLayout { offset : 0, bytes_per_row : Some(row), rows_per_image : None };
        let size = Extent3d { width, height : bytes.len() as u32 / row, depth_or_array_layers : 1 };
        self.queue.write_texture(TexelCopyTextureInfo { origin, ..texture.as_image_copy() }, bytes, rows, size);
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
        let mut encoder = self.device.create_command_encoder(&Default::default());
        let (drawing, spared, text) = {
            let shared = self.shared.lock().unwrap();
            (shared.drawing(), shared.spared, shared.text)
        };
        let settings = [drawing, text as u32].map(u32::to_le_bytes);
        self.queue.write_buffer(&self.settings, 0, settings.as_flattened());
        if drawing == 2 {
            let enlarged = self.enlarged.create_view(&Default::default());
            self.draw_picture(&mut begin(&mut encoder, &enlarged), 0, &self.enlarged);
        } else if drawing == 3 {
            self.draw_larger(&mut encoder, spared);
        }
        let enlarged = if drawing == 3 { &self.work.last().unwrap().result } else { &self.enlarged };
        let size_in_pixels = [self.config.width, self.config.height];
        let menu = menu.map(|menu| (&menu.shapes, ScreenDescriptor { size_in_pixels, pixels_per_point : menu.pixels_per_point }));
        if let Some((shapes, size)) = &menu {
            // It only has commands of its own for shapes that we do not use
            self.menu.update_buffers(&self.device, &self.queue, &mut encoder, shapes, size);
        }
        let mut pass = begin(&mut encoder, &view);
        let Place { left, top, scale } = self.place();
        let (width, height) = self.size_at(scale);
        pass.set_viewport(left, top, width as f32, height as f32, 0.0, 1.0);
        self.draw_picture(&mut pass, 1, enlarged);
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

    /// Uses pipeline number `n`. Only the second one reads what the first one
    /// or a network has drawn.
    fn draw_picture(&self, pass : &mut RenderPass, n : usize, enlarged : &Texture) {
        let large = self.large.create_view(&TextureViewDescriptor { dimension : Some(TextureViewDimension::D2Array), ..Default::default() });
        let [picture, enlarged, inks, shapes] = [&self.picture, enlarged, &self.inks, &self.shapes].map(|texture| texture.create_view(&Default::default()));
        let resources = [
            BindingResource::TextureView(&picture),
            BindingResource::TextureView(&large),
            BindingResource::Sampler(&self.sampler),
            self.settings.as_entire_binding(),
            BindingResource::TextureView(&enlarged),
            BindingResource::TextureView(&inks),
            BindingResource::TextureView(&shapes),
        ];
        let entries = resources.into_iter().zip(0..).map(|(resource, binding)| BindGroupEntry { binding, resource });
        // Each has a place only for what it reads
        let entries : Vec<_> = entries.filter(|entry| n == 1 || entry.binding < 3).collect();
        let bindings = self.device.create_bind_group(&BindGroupDescriptor {
            label : None,
            layout : &self.pipelines[n].get_bind_group_layout(0),
            entries : &entries,
        });
        pass.set_pipeline(&self.pipelines[n]);
        pass.set_bind_group(0, &bindings, &[]);
        pass.draw(0..4, 0..1);
    }
}

/// Begins to draw into an empty picture.
fn begin<'a>(encoder : &'a mut CommandEncoder, view : &TextureView) -> RenderPass<'a> {
    encoder.begin_render_pass(&RenderPassDescriptor {
        color_attachments : &[Some(RenderPassColorAttachment {
            view,
            depth_slice : None,
            resolve_target : None,
            ops : Operations { load : LoadOp::Clear(Color::BLACK), store : StoreOp::Store },
        })],
        ..Default::default()
    })
}

/// What `Screen::load` fills: the four numbers of a `Shown` for the picture, the
/// two for its letters, and the plain colors.
fn inputs(device : &Device, size : (u32, u32)) -> [Texture; 3] {
    [TextureFormat::Rgba32Uint, TextureFormat::Rg32Uint, network::COLORS].map(|format| texture(device, format, size, TextureUsages::COPY_DST))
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

/// Draws one rectangle with the function `name` of `screen.wgsl`.
fn pipeline(device : &Device, name : &str, format : TextureFormat) -> RenderPipeline {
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
            entry_point : Some(name),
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

    /// The graphics card understands both shaders of the window. Mistakes in
    /// them are found when a pipeline is made, and make it panic.
    #[test]
    fn shaders() {
        match gpu::open(&gpu::instance(), None) {
            Ok((_, device, _)) => ["enlarge", "show"].iter().for_each(|name| drop(pipeline(&device, name, ENLARGED))),
            Err(error) => eprintln!("no graphics card, skipped: {error}"),
        }
    }
}
