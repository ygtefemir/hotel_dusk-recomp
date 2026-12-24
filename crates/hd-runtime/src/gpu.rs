//! Draws the scenes of the 3D engine with the graphics card. `raster` does the
//! same without one and explains the rules. Source of the calls:
//! docs.rs/wgpu.
//!
//! Every scene is drawn twice. The small picture has the size of the screen
//! and is what the DS would show; the game gets this one. The large picture is
//! only for the window: with exact corners and smooth edges. A scene of flat
//! drawings has no large picture, because it would show nothing more.

use crate::geometry::{Corner, Polygon, Scene};
use crate::io::Io;
use crate::letters::Letters;
use crate::origin::{Origins, PICTURES};
use crate::raster::{self, PART_BITS, Pixel};
use crate::video::{HEIGHT, WIDTH};
use crate::vram::{Area, Vram};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use wgpu::*;

/// Colors from 0 to 63, with room for the parts that mixing leaves.
const COLORS : TextureFormat = TextureFormat::Rgba16Float;
const COLOR_SIZE : usize = 8;
const LARGE_COLORS : TextureFormat = TextureFormat::Rgba8Unorm;
const DEPTHS : TextureFormat = TextureFormat::Depth24PlusStencil8;
/// Textures, then their palettes.
const TEXTURE_SIZE : usize = 0x8_0000;
const MEMORY_SIZE : usize = TEXTURE_SIZE + 0x2_0000;

/// Polygons that are drawn in one go.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Kind {
    /// The solid pixels of any polygon.
    Solid,
    /// The translucent ones, with their polygon ID.
    Translucent { id : u32, rule : Rule },
}

/// What the distance of translucent pixels does.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Rule {
    /// They do not hide what comes later.
    Shows,
    Hides,
    /// They are only drawn on something at the same distance. The game marks an
    /// object like that: it draws it again in one color.
    Equal,
}

const KINDS : [Kind; 4] = {
    let id = 0;
    [Kind::Solid, Kind::Translucent { id, rule : Rule::Shows }, Kind::Translucent { id, rule : Rule::Hides }, Kind::Translucent { id, rule : Rule::Equal }]
};

/// Corners of the largest polygon: a rectangle that is cut on all six sides of
/// the view.
const MOST_CORNERS : u32 = 10;
/// Pixels are divided into so many parts for smooth edges.
const SAMPLES : u32 = 4;

/// What the window and the painter tell each other.
#[derive(Default)]
pub struct Large {
    /// How many times larger than the screen of the DS the pictures should be.
    /// 0 for no large pictures.
    pub scale : u32,
    /// Mix the pixels of textures in 3D scenes, so that they are no squares.
    pub soft : bool,
    /// Draw the lines of 2D pictures smoothly.
    pub sharp : bool,
    /// Draw letters as smooth lines.
    pub text : bool,
    /// What a slow graphics card does not have to do.
    pub spared : Spared,
    /// The large pictures, by their number in `Origins`.
    pub pictures : Option<Texture>,
    pub letters : Letters,
}

/// Each one also spares what the ones before it do.
#[derive(Clone, Copy, Debug, Default, PartialEq, PartialOrd)]
pub enum Spared {
    #[default]
    Nothing,
    /// The better network for drawings; the small one has to do.
    LargeNetwork,
    /// Both networks: lines are found with edges.wgsl.
    Networks,
    /// Looking for lines: pixels are only mixed.
    Lines,
}

impl Large {
    /// `soft` in gpu.wgsl, for textures.
    fn mixing(&self) -> u32 {
        match (self.soft, self.spared) {
            (false, _) => 0,
            (true, Spared::Lines) => 1,
            (true, _) => 2,
        }
    }

    /// `soft` in screen.wgsl, for the 2D pictures.
    pub fn drawing(&self) -> u32 {
        match (self.sharp, self.spared) {
            (false, _) => 0,
            (true, Spared::Lines) => 1,
            (true, Spared::Networks) => 2,
            (true, _) => 3,
        }
    }
}

/// A game that waits longer than this for a picture may get too slow: it has
/// 16.7 ms for everything.
const LONG_WAIT : Duration = Duration::from_millis(5);
/// So many pictures are looked at together, and if so many of them are late, the
/// next ones are less work. One late picture means nothing: Windows may have
/// been busy.
const WATCHED : u32 = 10;
const TOO_MANY : u32 = 6;
/// What the graphics card has to do, less with every step: the largest scale,
/// and what it is spared.
const STEPS : [(u32, Spared); 7] = [
    (u32::MAX, Spared::Nothing),
    (u32::MAX, Spared::LargeNetwork),
    (u32::MAX, Spared::Networks),
    (4, Spared::Networks),
    (4, Spared::Lines),
    (3, Spared::Lines),
    (2, Spared::Lines),
];
/// After so many good pictures in a row the last step is taken back. If that was
/// wrong, the next time needs twice as many.
const GOOD : u32 = 600;

/// Makes the large pictures less work if the graphics card is too slow for them.
struct Pace {
    step : usize,
    pictures : u32,
    late : u32,
    good : u32,
    good_needed : u32,
}

impl Default for Pace {
    fn default() -> Pace {
        Pace { step : 0, pictures : 0, late : 0, good : 0, good_needed : GOOD }
    }
}

impl Pace {
    /// The game had to wait for a picture.
    fn waited(&mut self, time : Duration) {
        let late = time > LONG_WAIT;
        self.pictures += 1;
        self.late += late as u32;
        self.good = if late { 0 } else { self.good + 1 };
        if self.pictures == WATCHED {
            if self.late >= TOO_MANY && self.step + 1 < STEPS.len() {
                self.step += 1;
            }
            (self.pictures, self.late) = (0, 0);
        }
        if self.good == self.good_needed && self.step > 0 {
            self.step -= 1;
            self.good = 0;
            self.good_needed *= 2;
        }
    }
}

/// One size of the pictures.
struct Drawing {
    /// For each of `KINDS`.
    pipelines : [RenderPipeline; 4],
    corners : u32,
    /// The largest value of a color.
    white : f64,
}

pub struct Painter {
    device : Device,
    queue : Queue,
    layout : BindGroupLayout,
    small : Drawing,
    large : Drawing,
    colors : Texture,
    depths : Texture,
    /// Colors and depths of the large picture, before the parts of its pixels
    /// are put together.
    large_targets : Option<[Texture; 2]>,
    shared : Arc<Mutex<Large>>,
    pace : Pace,
    settings : Buffer,
    memory : Buffer,
    /// Polygons and their corners; replaced when a scene has more.
    lists : [Buffer; 2],
    /// Brings the picture back from the graphics card.
    picture : Buffer,
    /// What draws the small picture.
    submission : Option<SubmissionIndex>,
    bytes : Vec<u8>,
}

/// Something in the scene that only `raster` can do.
pub fn missing(io : &Io, scene : &Scene) -> Option<&'static str> {
    let any = |test : fn(&Polygon) -> bool| scene.polygons.iter().any(test);
    if raster::background(io).alpha == 0 {
        return Some("ekran kartında boş arka plan");
    }
    if scene.polygons.iter().any(|polygon| is_equal(polygon) && !is_mark(polygon, scene)) {
        return Some("ekran kartında eşit derinlik");
    }
    if io.rules.control >> 3 & 1 == 0 && any(raster::is_translucent) {
        return Some("ekran kartında karıştırmasız saydamlık");
    }
    None
}

/// The way to the graphics cards. On Windows not Vulkan: with it the driver of
/// NVIDIA needs minutes to prepare the shader of the small picture.
pub fn instance() -> Instance {
    let backends = if cfg!(windows) { Backends::DX12 } else { Backends::all() };
    Instance::new(InstanceDescriptor { backends, ..InstanceDescriptor::new_without_display_handle() })
}

/// Opens the graphics card, for a window if there is one.
pub fn open(instance : &Instance, surface : Option<&Surface>) -> Result<(Adapter, Device, Queue), String> {
    // Of two graphics cards the faster one: the one next to the processor can be
    // much too slow for a large monitor
    let options = RequestAdapterOptions {
        power_preference : PowerPreference::HighPerformance,
        compatible_surface : surface,
        ..Default::default()
    };
    let adapter = pollster::block_on(instance.request_adapter(&options)).map_err(|e| e.to_string())?;
    let (device, queue) =
        pollster::block_on(adapter.request_device(&DeviceDescriptor::default())).map_err(|e| e.to_string())?;
    Ok((adapter, device, queue))
}

impl Painter {
    pub fn new(device : Device, queue : Queue, shared : Arc<Mutex<Large>>) -> Painter {
        let layout = layout(&device);
        let shader = shader(&device, concat!(include_str!("edges.wgsl"), include_str!("gpu.wgsl")));
        // Preparing a shader takes seconds, so all of them are done at once
        let [small, large] = std::thread::scope(|threads| {
            let pipelines = [false, true].map(|large| {
                let (device, layout, shader) = (&device, &layout, &shader);
                KINDS.map(|kind| threads.spawn(move || pipeline(device, layout, shader, kind, large)))
            });
            // Only a bug in the shader makes it panic, and then the game cannot go on
            pipelines.map(|pipelines| pipelines.map(|thread| thread.join().unwrap()))
        });
        Painter {
            small : Drawing { pipelines : small, corners : 4, white : 1.0 },
            large : Drawing { pipelines : large, corners : MOST_CORNERS, white : 63.0 },
            colors : target(&device, COLORS, 1, 1, 1, TextureUsages::COPY_SRC),
            depths : target(&device, DEPTHS, 1, 1, 1, TextureUsages::empty()),
            large_targets : None,
            shared,
            pace : Pace::default(),
            settings : buffer(&device, 32, BufferUsages::UNIFORM),
            memory : buffer(&device, MEMORY_SIZE, BufferUsages::STORAGE),
            lists : [0; 2].map(|_| buffer(&device, 0x1_0000, BufferUsages::STORAGE)),
            picture : buffer(&device, WIDTH * HEIGHT * COLOR_SIZE, BufferUsages::MAP_READ),
            submission : None,
            bytes : vec![0; MEMORY_SIZE],
            layout,
            device,
            queue,
        }
    }

    /// The letters for the window. None if it does not need them: they are also
    /// kept apart from smooth drawings, which would change them, too.
    pub fn with_letters<T>(&self, work : impl FnOnce(&mut Letters) -> T) -> Option<T> {
        let mut shared = self.shared.lock().unwrap();
        (shared.sharp || shared.text).then(|| work(&mut shared.letters))
    }

    /// Begins to draw the same as `raster::draw`, if nothing is `missing`. The
    /// large picture gets a number in `origins`.
    pub fn start(&mut self, io : &Io, vram : &Vram, scene : &Scene, origins : &mut Origins) {
        let mut lists = Lists::default();
        let (solid, translucent) = raster::in_order(scene);
        solid.into_iter().for_each(|polygon| lists.add(polygon, false));
        translucent.into_iter().for_each(|polygon| lists.add(polygon, true));
        self.load(io, vram, scene, &lists);

        let mut encoder = self.device.create_command_encoder(&Default::default());
        let [colors, depths] = [&self.colors, &self.depths].map(|texture| texture.create_view(&Default::default()));
        self.paint(io, &mut encoder, &lists.steps, &self.small, [&colors, &depths], None);
        let target = TexelCopyBufferInfo {
            buffer : &self.picture,
            layout : TexelCopyBufferLayout {
                offset : 0,
                bytes_per_row : Some((WIDTH * COLOR_SIZE) as u32),
                rows_per_image : None,
            },
        };
        encoder.copy_texture_to_buffer(self.colors.as_image_copy(), target, self.colors.size());
        self.submission = Some(self.queue.submit([encoder.finish()]));
        // Its distances would need a different depth for each pixel
        if !scene.depth_is_w && !is_flat(scene) {
            self.draw_large(io, &lists.steps, origins);
        }
    }

    fn draw_large(&mut self, io : &Io, steps : &[(Kind, u32, u32)], origins : &mut Origins) {
        let mut shared = self.shared.lock().unwrap();
        let scale = shared.scale.min(STEPS[self.pace.step].0);
        if scale == 0 {
            return;
        }
        let pictures = match &shared.pictures {
            Some(pictures) if pictures.width() == WIDTH as u32 * scale => pictures.clone(),
            _ => {
                origins.clear();
                let target = |format, layers, samples, usage| target(&self.device, format, scale, layers, samples, usage);
                self.large_targets = Some([LARGE_COLORS, DEPTHS].map(|format| target(format, 1, SAMPLES, TextureUsages::empty())));
                let usage = TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_SRC;
                shared.pictures.insert(target(LARGE_COLORS, PICTURES as u32, 1, usage)).clone()
            }
        };
        drop(shared);
        let Some(targets) = &self.large_targets else { return };
        let [colors, depths] = targets.each_ref().map(|texture| texture.create_view(&Default::default()));
        let picture = pictures.create_view(&TextureViewDescriptor {
            dimension : Some(TextureViewDimension::D2),
            base_array_layer : origins.new_picture() as u32,
            array_layer_count : Some(1),
            ..Default::default()
        });
        let mut encoder = self.device.create_command_encoder(&Default::default());
        self.paint(io, &mut encoder, steps, &self.large, [&colors, &depths], Some(&picture));
        self.queue.submit([encoder.finish()]);
    }

    /// Sends everything that the shader reads.
    fn load(&mut self, io : &Io, vram : &Vram, scene : &Scene, lists : &Lists) {
        let control = io.rules.control as u32;
        let mixing = {
            let mut shared = self.shared.lock().unwrap();
            shared.spared = STEPS[self.pace.step].1;
            shared.mixing()
        };
        let settings = [
            (WIDTH as f32).to_bits(),
            (HEIGHT as f32).to_bits(),
            scene.depth_is_w as u32,
            control & 1,
            raster::smallest_alpha(io) as u32,
            mixing,
        ];
        self.queue.write_buffer(&self.settings, 0, &bytes(&settings));
        let (textures, palettes) = self.bytes.split_at_mut(TEXTURE_SIZE);
        vram.copy(Area::Texture, textures);
        vram.copy(Area::TexturePalette, palettes);
        self.queue.write_buffer(&self.memory, 0, &self.bytes);
        for (buffer, list) in self.lists.iter_mut().zip([&lists.polygons, &lists.corners]) {
            let list = bytes(list);
            if list.len() as u64 > buffer.size() {
                *buffer = self::buffer(&self.device, list.len().next_power_of_two(), BufferUsages::STORAGE);
            }
            self.queue.write_buffer(buffer, 0, &list);
        }
    }

    /// Draws into `colors`, and from there with smooth edges into `smooth`.
    fn paint(
        &self,
        io : &Io,
        encoder : &mut CommandEncoder,
        steps : &[(Kind, u32, u32)],
        drawing : &Drawing,
        [colors, depths] : [&TextureView; 2],
        smooth : Option<&TextureView>,
    ) {
        let empty = raster::background(io);
        let part = (empty.alpha + 1) as f64 / 32.0;
        let [r, g, b] = empty.color.map(|value| value as f64 / drawing.white);
        let buffers = [&self.settings, &self.lists[0], &self.lists[1], &self.memory];
        let entry = |n : usize| BindGroupEntry { binding : n as u32, resource : buffers[n].as_entire_binding() };
        let bindings = self.device.create_bind_group(&BindGroupDescriptor {
            label : None,
            layout : &self.layout,
            entries : &[0, 1, 2, 3].map(entry),
        });
        let mut pass = encoder.begin_render_pass(&RenderPassDescriptor {
            color_attachments : &[Some(RenderPassColorAttachment {
                view : colors,
                depth_slice : None,
                resolve_target : smooth,
                ops : Operations {
                    load : LoadOp::Clear(Color { r, g, b, a : part }),
                    store : if smooth.is_some() { StoreOp::Discard } else { StoreOp::Store },
                },
            })],
            depth_stencil_attachment : Some(RenderPassDepthStencilAttachment {
                view : depths,
                depth_ops : Some(Operations { load : LoadOp::Clear(empty.depth as f32 / 0xFF_FFFF as f32), store : StoreOp::Discard }),
                stencil_ops : Some(Operations { load : LoadOp::Clear(0), store : StoreOp::Discard }),
            }),
            ..Default::default()
        });
        pass.set_bind_group(0, &bindings, &[]);
        for &(kind, start, end) in steps {
            // The stencil keeps the ID of the last translucent polygon, plus one
            let (number, mark) = match kind {
                Kind::Solid => (0, 0),
                Kind::Translucent { id, rule } => (1 + rule as usize, id + 1),
            };
            pass.set_pipeline(&drawing.pipelines[number]);
            pass.set_stencil_reference(mark);
            pass.draw(0..drawing.corners, start..end);
        }
    }

    /// Waits for the small picture. The large one may still be drawn.
    pub fn finish(&mut self) -> Result<Vec<Pixel>, String> {
        let lost = "ekran kartı resmi vermedi";
        let start = Instant::now();
        let (tell, answer) = std::sync::mpsc::channel();
        self.picture.map_async(MapMode::Read, .., move |result| {
            let _ = tell.send(result);
        });
        self.device.poll(PollType::Wait { submission_index : self.submission.take(), timeout : None }).map_err(|e| e.to_string())?;
        answer.recv().map_err(|_| lost)?.map_err(|e| e.to_string())?;
        self.pace.waited(start.elapsed());
        let pixels = {
            let picture = self.picture.get_mapped_range(..).map_err(|e| e.to_string())?;
            picture.as_chunks::<COLOR_SIZE>().0.iter().map(pixel).collect()
        };
        self.picture.unmap();
        Ok(pixels)
    }
}
fn is_equal(polygon : &Polygon) -> bool {
    polygon.attributes >> 14 & 1 == 1
}

/// Whether a polygon is only drawn over another one with the same corners. Then
/// both have exactly the same distances. The DS also takes those that are nearly
/// the same, which a graphics card cannot do.
fn is_mark(polygon : &Polygon, scene : &Scene) -> bool {
    let place = |corner : &Corner| (corner.x, corner.y, corner.depth, corner.w);
    let is_below = |other : &Polygon| !is_equal(other) && other.corners.iter().map(place).eq(polygon.corners.iter().map(place));
    let hides = polygon.attributes >> 11 & 1 == 1;
    matches!(polygon.attributes >> 16 & 0x1F, 1..=30) && !hides && scene.polygons.iter().any(is_below)
}

/// Whether a scene has only upright rectangles, and at least one texture of the
/// size of the screen if it has any. That is how people are drawn, as one picture
/// or put together from many tiles, often in front of enlarged pictures. Seams
/// would show if each tile were made smooth by itself, so the window does it with
/// the finished picture.
fn is_flat(scene : &Scene) -> bool {
    let is_upright = |polygon : &Polygon| polygon.corners.len() == 4 && sides(polygon).all(|(a, b)| a.w == b.w && (a.x == b.x || a.y == b.y));
    let mut textured = scene.polygons.iter().filter(|polygon| polygon.texture >> 26 & 7 != 0).peekable();
    scene.polygons.iter().all(is_upright) && (textured.peek().is_none() || textured.any(is_tile))
}

/// Whether the texture of an upright rectangle has the size of the screen.
fn is_tile(polygon : &Polygon) -> bool {
    sides(polygon).all(|(a, b)| {
        let length = a.x.abs_diff(b.x) + a.y.abs_diff(b.y);
        let [s, t] = [3, 4].map(|n| a.values[n].abs_diff(b.values[n]));
        // Both are rounded, by up to a pixel and by up to a 16th
        s.min(t) == 0 && s.max(t).abs_diff(length * 16) <= 16
    })
}

/// The corners of a polygon, each with the next one.
fn sides(polygon : &Polygon) -> impl Iterator<Item = (&Corner, &Corner)> {
    polygon.corners.iter().zip(polygon.corners.iter().cycle().skip(1))
}

/// The polygons of a scene as the shader wants them, in the order in which
/// they are drawn.
#[derive(Default)]
struct Lists {
    polygons : Vec<u32>,
    corners : Vec<u32>,
    count : u32,
    /// What to draw, and the first and last polygon for it.
    steps : Vec<(Kind, u32, u32)>,
}

impl Lists {
    fn add(&mut self, polygon : &Polygon, translucent : bool) {
        if let Some((a, b)) = raster::thin_line(polygon) {
            self.shape(polygon, &[*a, *b], true, translucent);
        } else if polygon.attributes >> 16 & 0x1F == 0 {
            raster::frame_lines(polygon).for_each(|(a, b)| self.shape(polygon, &[*a, *b], true, translucent));
        } else {
            self.shape(polygon, &polygon.corners, false, translucent);
        }
    }

    /// Draws the polygons from `start` on, together with those before them if
    /// that makes no difference.
    fn step(&mut self, kind : Kind, start : u32) {
        match self.steps.last_mut() {
            Some((last, _, end)) if *last == kind && *end == start => *end = self.count,
            _ => self.steps.push((kind, start, self.count)),
        }
    }

    fn shape(&mut self, polygon : &Polygon, corners : &[Corner], is_line : bool, translucent : bool) {
        let first = self.corners.len() / 11;
        for corner in corners {
            let place = [corner.x << PART_BITS, corner.y, corner.depth, corner.w];
            self.corners.extend(place.into_iter().chain(corner.values).map(|value| value as i32 as u32));
            self.corners.extend(corner.exact.map(f32::to_bits));
        }
        let range = |of : fn(&Corner) -> i64, limit : usize| {
            let (least, most) = (corners.iter().map(of).min().unwrap(), corners.iter().map(of).max().unwrap());
            // A line has a pixel even where it has no length
            [least, most + is_line as i64].map(|value| value.clamp(0, limit as i64) as u32)
        };
        let ([left, right], [top, bottom]) = (range(|corner| corner.x, WIDTH), range(|corner| corner.y, HEIGHT));
        // Of a line that is not level, the last row is not drawn
        let bottom = if is_line && corners[0].y != corners[1].y { bottom.min(corners[1].y.max(0) as u32) } else { bottom };
        let Polygon { attributes, texture, palette, .. } = *polygon;
        self.polygons.extend([first as u32, corners.len() as u32, is_line as u32, attributes, texture, palette]);
        self.polygons.extend([left, top, right, bottom]);
        let start = self.count;
        self.count += 1;
        // A texture can have solid pixels in a translucent polygon, unless the
        // polygon makes all of them translucent
        if !translucent || matches!(attributes >> 16 & 0x1F, 0 | 31) {
            self.step(Kind::Solid, start);
        }
        if translucent {
            let rule = match (is_equal(polygon), attributes >> 11 & 1 == 1) {
                (true, _) => Rule::Equal,
                (false, true) => Rule::Hides,
                (false, false) => Rule::Shows,
            };
            self.step(Kind::Translucent { id : attributes >> 24 & 0x3F, rule }, start);
        }
    }
}

fn bytes(values : &[u32]) -> Vec<u8> {
    values.iter().flat_map(|value| value.to_le_bytes()).collect()
}

/// A finished pixel, from four half floats.
fn pixel(bytes : &[u8; COLOR_SIZE]) -> Pixel {
    let [r, g, b, part] = std::array::from_fn(|n| half(u16::from_le_bytes([bytes[n * 2], bytes[n * 2 + 1]])));
    Pixel { color : [r, g, b].map(|value| value as u32), alpha : (part * 32.0) as u32 - 1 }
}

/// Only for positive numbers. They have 5 bits for the exponent and 10 for
/// the digits after a hidden first one.
fn half(bits : u16) -> f32 {
    let (exponent, digits) = (bits >> 10 & 0x1F, bits as u32 & 0x3FF);
    if exponent == 0 { 0.0 } else { f32::from_bits((exponent as u32 + 112) << 23 | digits << 13) }
}

/// A shader from its text.
pub fn shader(device : &Device, text : &str) -> ShaderModule {
    device.create_shader_module(ShaderModuleDescriptor { label : None, source : ShaderSource::Wgsl(text.into()) })
}

fn buffer(device : &Device, size : usize, usage : BufferUsages) -> Buffer {
    let usage = usage | BufferUsages::COPY_DST;
    device.create_buffer(&BufferDescriptor { label : None, size : size as u64, usage, mapped_at_creation : false })
}

/// `layers` pictures to draw into, each `scale` times as large as the screen.
fn target(device : &Device, format : TextureFormat, scale : u32, layers : u32, samples : u32, usage : TextureUsages) -> Texture {
    device.create_texture(&TextureDescriptor {
        label : None,
        size : Extent3d { width : WIDTH as u32 * scale, height : HEIGHT as u32 * scale, depth_or_array_layers : layers },
        mip_level_count : 1,
        sample_count : samples,
        dimension : TextureDimension::D2,
        format,
        usage : TextureUsages::RENDER_ATTACHMENT | usage,
        view_formats : &[],
    })
}

/// What the shader reads: the settings and three lists.
fn layout(device : &Device) -> BindGroupLayout {
    let entry = |binding : u32| BindGroupLayoutEntry {
        binding,
        visibility : ShaderStages::VERTEX_FRAGMENT,
        ty : BindingType::Buffer {
            ty : if binding == 0 { BufferBindingType::Uniform } else { BufferBindingType::Storage { read_only : true } },
            has_dynamic_offset : false,
            min_binding_size : None,
        },
        count : None,
    };
    device.create_bind_group_layout(&BindGroupLayoutDescriptor { label : None, entries : &[0, 1, 2, 3].map(entry) })
}

fn pipeline(device : &Device, layout : &BindGroupLayout, shader : &ShaderModule, kind : Kind, large : bool) -> RenderPipeline {
    // Polygons with the same ID shine through only once
    let (entry_points, compare, blend, rule) = match kind {
        Kind::Solid => (["solid", "large_solid"], CompareFunction::Always, BlendState::REPLACE, Rule::Hides),
        Kind::Translucent { rule, .. } => {
            let mix = |src_factor, dst_factor, operation| BlendComponent { src_factor, dst_factor, operation };
            let blend = BlendState {
                color : mix(BlendFactor::One, BlendFactor::OneMinusSrcAlpha, BlendOperation::Add),
                alpha : mix(BlendFactor::One, BlendFactor::One, BlendOperation::Max),
            };
            (["translucent", "large_translucent"], CompareFunction::NotEqual, blend, rule)
        }
    };
    let face = StencilFaceState { compare, pass_op : StencilOperation::Replace, ..StencilFaceState::IGNORE };
    let layout = device.create_pipeline_layout(&PipelineLayoutDescriptor {
        label : None,
        bind_group_layouts : &[Some(layout)],
        immediate_size : 0,
    });
    device.create_render_pipeline(&RenderPipelineDescriptor {
        label : None,
        layout : Some(&layout),
        vertex : VertexState {
            module : shader,
            entry_point : Some(if large { "large_corner" } else { "corner" }),
            compilation_options : Default::default(),
            buffers : &[],
        },
        primitive : PrimitiveState { topology : PrimitiveTopology::TriangleStrip, ..Default::default() },
        depth_stencil : Some(DepthStencilState {
            format : DEPTHS,
            depth_write_enabled : Some(rule == Rule::Hides),
            depth_compare : Some(if rule == Rule::Equal { CompareFunction::Equal } else { CompareFunction::Less }),
            stencil : StencilState { front : face, back : face, read_mask : 0xFF, write_mask : 0xFF },
            bias : Default::default(),
        }),
        multisample : MultisampleState { count : if large { SAMPLES } else { 1 }, ..Default::default() },
        fragment : Some(FragmentState {
            module : shader,
            entry_point : Some(entry_points[large as usize]),
            compilation_options : Default::default(),
            targets : &[Some(ColorTargetState { format : if large { LARGE_COLORS } else { COLORS }, blend : Some(blend), write_mask : ColorWrites::ALL })],
        }),
        multiview_mask : None,
        cache : None,
    })
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::Memory;
    use std::sync::{LazyLock, MutexGuard, PoisonError};

    /// One for all tests, because it takes a while to start. None on a PC
    /// without a graphics card; the tests are skipped there.
    pub fn painter() -> MutexGuard<'static, Option<Painter>> {
        static PAINTER : LazyLock<Mutex<Option<Painter>>> = LazyLock::new(|| {
            let card = open(&instance(), None).inspect_err(|e| eprintln!("ekran kartı yok, atlandı: {e}")).ok();
            Mutex::new(card.map(|(_, device, queue)| Painter::new(device, queue, Default::default())))
        });
        PAINTER.lock().unwrap_or_else(PoisonError::into_inner)
    }

    impl Painter {
        pub fn card(&self) -> (&Device, &Queue) {
            (&self.device, &self.queue)
        }

        pub fn draw(&mut self, mem : &Memory, scene : &Scene, origins : &mut Origins) -> Vec<Pixel> {
            self.start(&mem.io, &mem.vram, scene, origins);
            self.finish().unwrap()
        }
    }

    /// Random colors as textures in banks A and B.
    fn textured_memory() -> Memory {
        let mut mem = Memory::default();
        mem.write32(0x0400_0240, 0x8080);
        (0..0x8000).step_by(4).for_each(|at| mem.write32(0x0680_0000 + at, (at + 1).wrapping_mul(0x9E37_79B1)));
        mem.write32(0x0400_0240, 0x8B83);
        mem.write16(raster::DISP3DCNT, 9);
        mem.write32(0x0400_0350, 31 << 16);
        mem.write32(0x0400_0354, 0x7FFF);
        mem.io.take_scene();
        mem
    }

    /// Each pixel shows one pixel of the texture.
    fn polygon(places : &[[i64; 2]], depth : i64, attributes : u32, texture : u32) -> Polygon {
        let corner = |&[x, y] : &[i64; 2]| Corner {
            x, y, depth,
            exact : [x as f32, y as f32],
            w : 4096,
            values : [63, 40, 63, (x - 20) * 16, (y - 10) * 16],
        };
        Polygon { corners : places.iter().map(corner).collect(), thin : false, attributes, texture, palette : 0 }
    }

    /// 100x80 pixels. Direct colors, 128x64 pixels, repeated.
    fn square(left : i64, depth : i64, attributes : u32) -> Polygon {
        let places = [[left, 10], [left, 90], [left + 100, 90], [left + 100, 10]];
        polygon(&places, depth, attributes, 7 << 26 | 3 << 16 | 4 << 20 | 3 << 23)
    }

    /// Draws a scene and gives the small and the large picture back.
    fn both_pictures(painter : &mut Painter, scale : u32, soft : bool, mem : &Memory, scene : &Scene) -> (Vec<Pixel>, Vec<[u8; 4]>) {
        let mut origins = Origins::default();
        *painter.shared.lock().unwrap() = Large { scale, soft, ..Large::default() };
        // The tests before this one may have kept the graphics card busy
        painter.pace = Pace::default();
        let small = painter.draw(mem, scene, &mut origins);
        let pictures = std::mem::take(&mut *painter.shared.lock().unwrap()).pictures.unwrap();
        let large = colors(painter, &pictures, origins.scene(0, 0).parts[0].0 >> 16 & 7);
        (small, large)
    }

    /// The large picture shows the same as the small one: where all corners are
    /// on whole pixels, each pixel is a square of the same color. A slanted
    /// edge is smooth and lies where the numbers say.
    #[test]
    fn large_picture() {
        const SCALE : u32 = 3;
        let mut painter = painter();
        let Some(painter) = painter.as_mut() else { return };
        let scene = Scene {
            polygons : vec![
                square(20, 5000, 31 << 16),
                square(70, 4000, 15 << 16),
                polygon(&[[0, 100], [0, 190], [90, 190]], 100, 31 << 16, 0),
            ],
            ..Scene::default()
        };
        let (small, large) = both_pictures(painter, SCALE, false, &textured_memory(), &scene);
        let width = WIDTH * SCALE as usize;
        for (at, color) in large.iter().enumerate().take(95 * SCALE as usize * width) {
            let pixel = small[at / width / SCALE as usize * WIDTH + at % width / SCALE as usize];
            let wanted = pixel.color.map(|c| c as f32 * 255.0 / 63.0);
            assert!((0..3).all(|n| (wanted[n] - color[n] as f32).abs() < 5.0), "{at}: {wanted:?} {color:?}");
        }
        // The edge goes from (0, 100) to (90, 190), so in every row one pixel is
        // cut in half
        for row in 0..90 * SCALE as usize {
            let row_of = &large[(100 * SCALE as usize + row) * width..][..width];
            let reds = [row_of[row.saturating_sub(1)][0], row_of[row][0], row_of[row + 1][0]];
            assert!(reds[2] == 0 && (60..200).contains(&reds[1]) && (row == 0 || reds[0] == 255), "{row}: {reds:?}");
        }
    }

    /// The colors of an enlarged texture stay between those of the four nearest
    /// pixels, and nothing from outside of the polygon gets in.
    #[test]
    fn soft_picture() {
        const SCALE : usize = 4;
        let mut painter = painter();
        let Some(painter) = painter.as_mut() else { return };
        let slanted = polygon(&[[0, 100], [0, 190], [90, 190]], 100, 31 << 16, 0);
        let scene = Scene { polygons : vec![square(20, 5000, 31 << 16), slanted], ..Scene::default() };
        let (small, large) = both_pictures(painter, SCALE as u32, true, &textured_memory(), &scene);
        let mut checked = 0;
        for (y, x) in (10 * SCALE..73 * SCALE).flat_map(|y| (20 * SCALE..119 * SCALE).map(move |x| (y, x))) {
            let four = nearest(x, y, SCALE).0.map(|(x, y)| small[y * WIDTH + x].color);
            // Where the two triangles of the square meet, the graphics card
            // looks half a pixel away
            let along = (90 * SCALE) as f32 - 0.8 * (x as f32 - (20 * SCALE) as f32);
            // A hole shows the empty background, which is black
            if (along - y as f32).abs() < 2.0 || four.contains(&[0; 3]) {
                continue;
            }
            for (n, &found) in large[y * WIDTH * SCALE + x][..3].iter().enumerate() {
                let [least, most] = [four.iter().map(|c| c[n]).min(), four.iter().map(|c| c[n]).max()].map(|c| c.unwrap() as f32 * 255.0 / 63.0);
                assert!((least - 6.0..most + 6.0).contains(&(found as f32)), "{x} {y}: {least} {most} {found}");
            }
            checked += 1;
        }
        assert!(checked > 5000, "{checked}");
    }

    /// The game marks an object by drawing it again, but not where something
    /// else is in front of it. Both pictures show that. Without the object
    /// below, the processor has to draw.
    #[test]
    fn marked_object() {
        const SCALE : u32 = 3;
        const MARK : u32 = 1 << 14 | 15 << 16;
        let mut painter = painter();
        let Some(painter) = painter.as_mut() else { return };
        let mem = textured_memory();
        // Slanted, so that every pixel has another distance
        let slanted = |attributes| {
            let mut object = polygon(&[[20, 10], [20, 90], [120, 80], [120, 20]], 0, attributes, 0);
            object.corners.iter_mut().zip([9000, 9000, 700_000, 700_000]).for_each(|(corner, depth)| corner.depth = depth);
            // The mark has another color
            object.corners.iter_mut().for_each(|corner| corner.values[2] = if attributes == MARK { 0 } else { 63 });
            object
        };
        let scene = |polygons| Scene { polygons, ..Scene::default() };
        let marked = scene(vec![square(70, 5000, 31 << 16), slanted(31 << 16), slanted(MARK)]);
        assert!(missing(&mem.io, &scene(vec![slanted(MARK)])).is_some());
        assert!(missing(&mem.io, &marked).is_none());
        let wanted = raster::draw(&mem.io, &mem.vram, &marked);
        let (small, large) = both_pictures(painter, SCALE, false, &mem, &marked);
        let plain = raster::draw(&mem.io, &mem.vram, &scene(vec![square(70, 5000, 31 << 16), slanted(31 << 16)]));
        assert!(wanted.iter().zip(&plain).filter(|(a, b)| a.color != b.color).count() > 2000);
        for (at, pixel) in wanted.iter().enumerate() {
            assert!((0..3).all(|n| pixel.color[n].abs_diff(small[at].color[n]) <= 1), "{at}");
            // Inside of the object, away from its edges
            let (x, y) = (at % WIDTH, at / WIDTH);
            if (22..118).contains(&x) && (22..78).contains(&y) && !(68..72).contains(&x) {
                let found = large[(y * SCALE as usize + 1) * WIDTH * SCALE as usize + x * SCALE as usize + 1];
                assert!((0..3).all(|n| (pixel.color[n] as f32 * 255.0 / 63.0 - found[n] as f32).abs() < 6.0), "{x} {y}: {pixel:?} {found:?}");
            }
        }
    }

    /// Only a graphics card that is late again and again gets less work. It gets
    /// more again after a while, and after a second failure only much later.
    #[test]
    fn slow_card_gets_less_work() {
        let mut pace = Pace::default();
        let mut watch = |late : u32, pictures : u32| {
            (0..pictures).for_each(|n| pace.waited(if n % WATCHED < late { 2 * LONG_WAIT } else { LONG_WAIT }));
            pace.step
        };
        assert_eq!([watch(TOO_MANY - 1, WATCHED), watch(TOO_MANY, WATCHED)], [0, 1]);
        assert_eq!([watch(0, GOOD - WATCHED), watch(0, WATCHED)], [1, 0]);
        assert_eq!([watch(WATCHED, WATCHED), watch(0, GOOD), watch(0, GOOD)], [1, 1, 0]);
        assert_eq!(watch(WATCHED, 9 * WATCHED), STEPS.len() - 1);
    }

    /// A slanted line in a texture is closer to a straight one than with a mix
    /// of the four nearest pixels.
    #[test]
    fn straight_lines() {
        const SCALE : usize = 4;
        let mut painter = painter();
        let Some(painter) = painter.as_mut() else { return };
        for slope in [0.3, 0.5, 1.0, 2.0] {
            // White below the line, black above it
            let is_white = |x : f32, y : f32| y - 32.0 > (x - 50.0) * slope;
            let mut mem = textured_memory();
            mem.write32(0x0400_0240, 0x8080);
            for (y, x) in (0..64).flat_map(|y| (0..128).map(move |x| (y, x))) {
                let color = if is_white(x as f32 + 0.5, y as f32 + 0.5) { 0xFFFF } else { 0x8000 };
                mem.write16(0x0680_0000 + (y * 128 + x) * 2, color);
            }
            mem.write32(0x0400_0240, 0x8B83);
            let mut whole = square(20, 5000, 31 << 16);
            whole.corners.iter_mut().for_each(|corner| corner.values[..3].fill(63));
            // Without something else the scene is flat and has no large picture
            let other = polygon(&[[0, 100], [0, 190], [90, 190]], 100, 31 << 16, 0);
            let scene = Scene { polygons : vec![whole, other], ..Scene::default() };
            let (small, large) = both_pictures(painter, SCALE as u32, true, &mem, &scene);
            let mut errors = [0.0; 2];
            for (y, x) in (12 * SCALE..70 * SCALE).flat_map(|y| (22 * SCALE..117 * SCALE).map(move |x| (y, x))) {
                let place = |at : usize, start : f32| (at as f32 + 0.5) / SCALE as f32 - start;
                let wanted = is_white(place(x, 20.0), place(y, 10.0)) as u32 as f32;
                let (four, [right, down]) = nearest(x, y, SCALE);
                let four = four.map(|(x, y)| small[y * WIDTH + x].color[0] as f32 / 63.0);
                let [upper, lower] = [0, 2].map(|n| four[n] + (four[n + 1] - four[n]) * right);
                errors[0] += (upper + (lower - upper) * down - wanted).abs();
                errors[1] += (large[y * WIDTH * SCALE + x][0] as f32 / 255.0 - wanted).abs();
            }
            assert!(errors[1] < errors[0] * 0.8, "{slope}: {errors:?}");
        }
    }

    /// The four pixels of the `square` at 20 around a place in the large
    /// picture, and how far it is from the first one to the next ones.
    fn nearest(x : usize, y : usize, scale : usize) -> ([(usize, usize); 4], [f32; 2]) {
        let place = |at : usize, first : usize, last : usize| {
            let at = (at as f32 + 0.5) / scale as f32 - 0.5;
            let low = at.floor();
            ([low, low + 1.0].map(|n| (n.max(0.0) as usize).clamp(first, last)), at - low)
        };
        let ((columns, right), (rows, down)) = (place(x, 20, 119), place(y, 10, 89));
        ([0, 1, 2, 3].map(|n| (columns[n % 2], rows[n / 2])), [right, down])
    }

    /// Tiles in the size of the screen need no large picture, also in front of an
    /// enlarged one. Something in space or only an enlarged picture does.
    #[test]
    fn flat_scenes() {
        let flat = |change : fn(&mut Polygon)| {
            let mut polygon = square(20, 0, 31 << 16);
            change(&mut polygon);
            is_flat(&Scene { polygons : vec![square(70, 0, 31 << 16), polygon], ..Scene::default() })
        };
        assert!(flat(|_| ()));
        assert!(!flat(|polygon| polygon.corners[2].w = 5000));
        assert!(!flat(|polygon| polygon.corners[2].x += 3));
        let enlarge = |polygon : &mut Polygon| polygon.corners.iter_mut().for_each(|corner| corner.values[3] /= 2);
        assert!(flat(enlarge));
        let changed = |change : &dyn Fn(&mut Polygon)| {
            let mut polygon = square(20, 0, 31 << 16);
            change(&mut polygon);
            polygon
        };
        let tile = || changed(&|_| ());
        let picture = || changed(&enlarge);
        let cover = || changed(&|polygon| polygon.texture = 0);
        for (polygons, wanted) in [
            (vec![], true),
            (vec![cover()], true),
            (vec![picture()], false),
            (vec![picture(), cover()], false),
            (vec![picture(), picture(), tile(), picture()], true),
        ] {
            assert_eq!(is_flat(&Scene { polygons, ..Scene::default() }), wanted);
        }
        assert!(flat(|polygon| (polygon.texture, polygon.corners[0].values[3]) = (0, 77)));
        assert!(!flat(|polygon| polygon.corners.truncate(3)));
    }

    /// One of the large pictures.
    pub fn colors(painter : &Painter, pictures : &Texture, number : u32) -> Vec<[u8; 4]> {
        let (width, height) = (pictures.width(), pictures.height());
        let target = buffer(&painter.device, (width * height * 4) as usize, BufferUsages::MAP_READ);
        let mut source = pictures.as_image_copy();
        source.origin.z = number;
        let layout = TexelCopyBufferLayout { offset : 0, bytes_per_row : Some(width * 4), rows_per_image : None };
        let mut encoder = painter.device.create_command_encoder(&Default::default());
        encoder.copy_texture_to_buffer(source, TexelCopyBufferInfo { buffer : &target, layout }, Extent3d { width, height, depth_or_array_layers : 1 });
        painter.queue.submit([encoder.finish()]);
        target.map_async(MapMode::Read, .., |result| result.unwrap());
        painter.device.poll(PollType::wait_indefinitely()).unwrap();
        target.get_mapped_range(..).unwrap().as_chunks::<4>().0.to_vec()
    }

    /// Half floats: 1, 63, 1/32 and 0.
    #[test]
    fn half_floats() {
        assert_eq!([0x3C00, 0x53E0, 0x2800, 0].map(half), [1.0, 63.0, 1.0 / 32.0, 0.0]);
    }

    /// Any scene looks like the one of `raster`: all kinds of textures,
    /// lines, wire-frames and translucent polygons, near and far.
    #[test]
    fn like_raster() {
        let mut painter = painter();
        let Some(painter) = painter.as_mut() else { return };
        let mut state = 1_u64;
        let mut random = move |end : u32| {
            // xorshift; the same numbers in every run
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state >> 20) as u32 % end
        };
        let mut mem = Memory::default();
        let banks = |mem : &mut Memory, control : u32, palettes : u8| {
            mem.write32(0x0400_0240, control);
            mem.write8(0x0400_0244, palettes);
        };
        // Banks A and B are textures, E has their palettes
        banks(&mut mem, 0x8080, 0x80);
        (0..0x4_0000).step_by(4).for_each(|at| mem.write32(0x0680_0000 + at, random(u32::MAX)));
        (0..0x1_0000).step_by(4).for_each(|at| mem.write32(0x0688_0000 + at, random(u32::MAX)));
        banks(&mut mem, 0x8B83, 0x83);
        mem.write16(raster::DISP3DCNT, 9);
        mem.write32(0x0400_0350, 31 << 16 | 0x2108);
        mem.write32(0x0400_0354, 0x7FFF);
        mem.io.take_scene();

        // Pixels with a small and with a large difference, the latter by
        // whether the scene is flat
        let (mut near, mut far) = (0, [0; 2]);
        for number in 0..60 {
            // In every second scene all corners of a polygon are at the same
            // distance
            let flat = number % 2 == 0;
            let polygons = (0..20).map(|_| {
                let w = 1 + random(0xFF_FFFF) as i64;
                let corners : Vec<Corner> = (0..3 + random(3)).map(|_| Corner {
                    x : random(257) as i64,
                    y : random(193) as i64,
                    exact : [0.0; 2],
                    depth : random(0x7FFF) as i64 * 0x200,
                    w : if flat { w } else { 1 + random(0xFF_FFFF) as i64 },
                    values : [64, 64, 64, 4096, 4096].map(|end| random(end) as i64),
                }).collect();
                let level = corners.iter().all(|corner| corner.y == corners[0].y);
                let alpha = [31, 31, 0, 1 + random(30)][random(4) as usize];
                // ID, alpha, whether it hides what comes later, texture mode
                let attributes = random(64) << 24 | alpha << 16 | random(2) << 11 | random(2) << 4;
                let texture = random(8) << 26 | random(2) << 29 | random(0x1000) << 16 | random(0x8000);
                Polygon { corners, thin : level || random(8) == 0, attributes, texture, palette : random(0x800) }
            });
            let scene = Scene { polygons : polygons.collect(), manual_order : random(2) == 0, depth_is_w : random(4) == 0 };
            let wanted = raster::draw(&mem.io, &mem.vram, &scene);
            let found = painter.draw(&mem, &scene, &mut Origins::default());
            for (a, b) in wanted.iter().zip(&found) {
                let colors = a.color.iter().zip(b.color).map(|(a, b)| a.abs_diff(b));
                let difference = colors.max().unwrap().max(a.alpha.abs_diff(b.alpha));
                near += (difference > 0) as usize;
                far[flat as usize] += (difference > 3) as usize;
            }
        }
        // The graphics card does not round after every layer. With a distance
        // for each corner it calculates with fewer digits, and may take the
        // neighbour in the texture
        let all = 60 * WIDTH * HEIGHT;
        assert!(near < all / 20 && far[0] < all / 2000 && far[1] == 0, "{near} and {far:?} of {all}");
    }
}
