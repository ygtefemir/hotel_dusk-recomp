//! Draws the scenes of the 3D engine with the graphics card. `raster` does the
//! same without one and explains the rules. Source of the calls:
//! docs.rs/wgpu.

use crate::geometry::{Corner, Polygon, Scene};
use crate::io::Io;
use crate::raster::{self, PART_BITS, Pixel};
use crate::video::{HEIGHT, WIDTH};
use crate::vram::{Area, Vram};
use wgpu::*;

/// Colors from 0 to 63, with room for the parts that mixing leaves.
const COLORS : TextureFormat = TextureFormat::Rgba16Float;
const COLOR_SIZE : usize = 8;
const DEPTHS : TextureFormat = TextureFormat::Depth24PlusStencil8;
/// Textures, then their palettes.
const TEXTURE_SIZE : usize = 0x8_0000;
const MEMORY_SIZE : usize = TEXTURE_SIZE + 0x2_0000;

/// Polygons that are drawn in one go.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Kind {
    /// The solid pixels of any polygon.
    Solid,
    /// The translucent ones, with their polygon ID. They can hide what comes
    /// later, or not.
    Translucent { id : u32, hides : bool },
}

pub struct Painter {
    device : Device,
    queue : Queue,
    layout : BindGroupLayout,
    solid : RenderPipeline,
    /// By whether the pixels hide what comes later.
    translucent : [RenderPipeline; 2],
    colors : Texture,
    depths : Texture,
    settings : Buffer,
    memory : Buffer,
    /// Polygons and their corners; replaced when a scene has more.
    lists : [Buffer; 2],
    /// Brings the picture back from the graphics card.
    picture : Buffer,
    bytes : Vec<u8>,
}

/// Something in the scene that only `raster` can do.
pub fn missing(io : &Io, scene : &Scene) -> Option<&'static str> {
    let any = |test : fn(&Polygon) -> bool| scene.polygons.iter().any(test);
    if raster::background(io).alpha == 0 {
        return Some("ekran kartında boş arka plan");
    }
    if any(|polygon| polygon.attributes >> 14 & 1 == 1) {
        return Some("ekran kartında eşit derinlik");
    }
    if io.get(raster::DISP3DCNT) >> 3 & 1 == 0 && any(raster::is_translucent) {
        return Some("ekran kartında karıştırmasız saydamlık");
    }
    None
}

impl Painter {
    pub fn new() -> Result<Painter, String> {
        let instance = Instance::new(InstanceDescriptor::new_without_display_handle());
        // Next to the processor, so that the picture has a short way back
        let options = RequestAdapterOptions { power_preference : PowerPreference::LowPower, ..Default::default() };
        let adapter = pollster::block_on(instance.request_adapter(&options)).map_err(|e| e.to_string())?;
        let (device, queue) =
            pollster::block_on(adapter.request_device(&DeviceDescriptor::default())).map_err(|e| e.to_string())?;

        let texture = |format, usage| {
            device.create_texture(&TextureDescriptor {
                label : None,
                size : Extent3d { width : WIDTH as u32, height : HEIGHT as u32, depth_or_array_layers : 1 },
                mip_level_count : 1,
                sample_count : 1,
                dimension : TextureDimension::D2,
                format,
                usage : TextureUsages::RENDER_ATTACHMENT | usage,
                view_formats : &[],
                texture_binding_view_dimension : None,
            })
        };
        let layout = layout(&device);
        let shader = device.create_shader_module(include_wgsl!("gpu.wgsl"));
        let pipeline = |kind| pipeline(&device, &layout, &shader, kind);
        Ok(Painter {
            solid : pipeline(Kind::Solid),
            translucent : [false, true].map(|hides| pipeline(Kind::Translucent { id : 0, hides })),
            colors : texture(COLORS, TextureUsages::COPY_SRC),
            depths : texture(DEPTHS, TextureUsages::empty()),
            settings : buffer(&device, 32, BufferUsages::UNIFORM),
            memory : buffer(&device, MEMORY_SIZE, BufferUsages::STORAGE),
            lists : [0; 2].map(|_| buffer(&device, 0x1_0000, BufferUsages::STORAGE)),
            picture : buffer(&device, WIDTH * HEIGHT * COLOR_SIZE, BufferUsages::MAP_READ),
            bytes : vec![0; MEMORY_SIZE],
            layout,
            device,
            queue,
        })
    }

    /// The same as `raster::draw`, if nothing is `missing`.
    pub fn draw(&mut self, io : &Io, vram : &Vram, scene : &Scene) -> Result<Vec<Pixel>, String> {
        let mut lists = Lists::default();
        let (solid, translucent) = raster::in_order(scene);
        solid.into_iter().for_each(|polygon| lists.add(polygon, false));
        translucent.into_iter().for_each(|polygon| lists.add(polygon, true));
        self.load(io, vram, scene, &lists);

        let mut encoder = self.device.create_command_encoder(&Default::default());
        self.paint(io, &mut encoder, &lists.steps);
        let target = TexelCopyBufferInfo {
            buffer : &self.picture,
            layout : TexelCopyBufferLayout {
                offset : 0,
                bytes_per_row : Some((WIDTH * COLOR_SIZE) as u32),
                rows_per_image : None,
            },
        };
        encoder.copy_texture_to_buffer(self.colors.as_image_copy(), target, self.colors.size());
        self.queue.submit([encoder.finish()]);
        self.fetch()
    }

    /// Sends everything that the shader reads.
    fn load(&mut self, io : &Io, vram : &Vram, scene : &Scene, lists : &Lists) {
        let control = io.get(raster::DISP3DCNT) as u32;
        let settings = [
            (WIDTH as f32).to_bits(),
            (HEIGHT as f32).to_bits(),
            scene.depth_is_w as u32,
            control & 1,
            raster::smallest_alpha(io) as u32,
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

    fn paint(&self, io : &Io, encoder : &mut CommandEncoder, steps : &[(Kind, u32, u32)]) {
        let empty = raster::background(io);
        let part = (empty.alpha + 1) as f64 / 32.0;
        let [r, g, b] = empty.color.map(|value| value as f64);
        let [colors, depths] = [&self.colors, &self.depths].map(|texture| texture.create_view(&Default::default()));
        let buffers = [&self.settings, &self.lists[0], &self.lists[1], &self.memory];
        let entry = |n : usize| BindGroupEntry { binding : n as u32, resource : buffers[n].as_entire_binding() };
        let bindings = self.device.create_bind_group(&BindGroupDescriptor {
            label : None,
            layout : &self.layout,
            entries : &[0, 1, 2, 3].map(entry),
        });
        let mut pass = encoder.begin_render_pass(&RenderPassDescriptor {
            color_attachments : &[Some(RenderPassColorAttachment {
                view : &colors,
                depth_slice : None,
                resolve_target : None,
                ops : Operations { load : LoadOp::Clear(Color { r, g, b, a : part }), store : StoreOp::Store },
            })],
            depth_stencil_attachment : Some(RenderPassDepthStencilAttachment {
                view : &depths,
                depth_ops : Some(Operations { load : LoadOp::Clear(empty.depth as f32 / 0xFF_FFFF as f32), store : StoreOp::Discard }),
                stencil_ops : Some(Operations { load : LoadOp::Clear(0), store : StoreOp::Discard }),
            }),
            ..Default::default()
        });
        pass.set_bind_group(0, &bindings, &[]);
        for &(kind, start, end) in steps {
            // The stencil keeps the ID of the last translucent polygon, plus one
            let (pipeline, mark) = match kind {
                Kind::Solid => (&self.solid, 0),
                Kind::Translucent { id, hides } => (&self.translucent[hides as usize], id + 1),
            };
            pass.set_pipeline(pipeline);
            pass.set_stencil_reference(mark);
            pass.draw(0..4, start..end);
        }
    }

    /// Waits for the finished picture.
    fn fetch(&self) -> Result<Vec<Pixel>, String> {
        let lost = "ekran kartı resmi vermedi";
        let (tell, answer) = std::sync::mpsc::channel();
        self.picture.map_async(MapMode::Read, .., move |result| {
            let _ = tell.send(result);
        });
        self.device.poll(PollType::wait_indefinitely()).map_err(|e| e.to_string())?;
        answer.recv().map_err(|_| lost)?.map_err(|e| e.to_string())?;
        let pixels = {
            let picture = self.picture.get_mapped_range(..).map_err(|e| e.to_string())?;
            picture.as_chunks::<COLOR_SIZE>().0.iter().map(pixel).collect()
        };
        self.picture.unmap();
        Ok(pixels)
    }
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
        let first = self.corners.len() / 9;
        for corner in corners {
            let place = [corner.x << PART_BITS, corner.y, corner.depth, corner.w];
            self.corners.extend(place.into_iter().chain(corner.values).map(|value| value as i32 as u32));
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
            let (id, hides) = (attributes >> 24 & 0x3F, attributes >> 11 & 1 == 1);
            self.step(Kind::Translucent { id, hides }, start);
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

fn buffer(device : &Device, size : usize, usage : BufferUsages) -> Buffer {
    let usage = usage | BufferUsages::COPY_DST;
    device.create_buffer(&BufferDescriptor { label : None, size : size as u64, usage, mapped_at_creation : false })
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

fn pipeline(device : &Device, layout : &BindGroupLayout, shader : &ShaderModule, kind : Kind) -> RenderPipeline {
    // Polygons with the same ID shine through only once
    let (entry_point, compare, blend, hides) = match kind {
        Kind::Solid => ("solid", CompareFunction::Always, BlendState::REPLACE, true),
        Kind::Translucent { hides, .. } => {
            let mix = |src_factor, dst_factor, operation| BlendComponent { src_factor, dst_factor, operation };
            let blend = BlendState {
                color : mix(BlendFactor::One, BlendFactor::OneMinusSrcAlpha, BlendOperation::Add),
                alpha : mix(BlendFactor::One, BlendFactor::One, BlendOperation::Max),
            };
            ("translucent", CompareFunction::NotEqual, blend, hides)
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
        vertex : VertexState { module : shader, entry_point : None, compilation_options : Default::default(), buffers : &[] },
        primitive : PrimitiveState { topology : PrimitiveTopology::TriangleStrip, ..Default::default() },
        depth_stencil : Some(DepthStencilState {
            format : DEPTHS,
            depth_write_enabled : Some(hides),
            depth_compare : Some(CompareFunction::Less),
            stencil : StencilState { front : face, back : face, read_mask : 0xFF, write_mask : 0xFF },
            bias : Default::default(),
        }),
        multisample : Default::default(),
        fragment : Some(FragmentState {
            module : shader,
            entry_point : Some(entry_point),
            compilation_options : Default::default(),
            targets : &[Some(ColorTargetState { format : COLORS, blend : Some(blend), write_mask : ColorWrites::ALL })],
        }),
        multiview_mask : None,
        cache : None,
    })
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::Memory;
    use std::sync::{LazyLock, Mutex, MutexGuard, PoisonError};

    /// One for all tests, because it takes a while to start. None on a PC
    /// without a graphics card; the tests are skipped there.
    pub fn painter() -> MutexGuard<'static, Option<Painter>> {
        static PAINTER : LazyLock<Mutex<Option<Painter>>> = LazyLock::new(|| {
            Mutex::new(Painter::new().inspect_err(|e| eprintln!("ekran kartı yok, atlandı: {e}")).ok())
        });
        PAINTER.lock().unwrap_or_else(PoisonError::into_inner)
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
            let found = painter.draw(&mem.io, &mem.vram, &scene).unwrap();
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
