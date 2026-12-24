//! Draws small pictures again in twice the size, with a neural network that has
//! learned from drawings how lines look. The networks are from Anime4K
//! (github.com/bloc97/Anime4K, MIT licence, see the folder anime4k). Their files
//! are shaders for video players; here only the numbers are read from them.
//!
//! A network has layers. Each number of a layer is a sum over the layers before
//! it: nine pixels around the place, each number times a weight. Four numbers
//! are always kept together in one pixel of a texture and called a group.

use crate::gpu;
use wgpu::*;

/// The better one, and one for which the graphics card needs a quarter of the work.
pub const LARGE : &str = include_str!("anime4k/Anime4K_Upscale_CNN_x2_UL.glsl");
pub const SMALL : &str = include_str!("anime4k/Anime4K_Upscale_CNN_x2_L.glsl");

/// The networks say in the names of their textures what is what: `conv2d_1_tf2`
/// is group 2 of the layer `conv2d_1`.
const GROUP : &str = "_tf";
/// The name of the picture itself.
const PICTURE : &str = "MAIN";

const NUMBERS : TextureFormat = TextureFormat::Rgba16Float;
/// The format of the pictures that go in and come out.
pub const COLORS : TextureFormat = TextureFormat::Rgba8Unorm;

/// Shaders work on squares of so many pixels.
const SQUARE : u32 = 8;

#[derive(Debug, Default)]
struct Layer {
    name : String,
    /// The layers that it reads: 0 is the picture, 1 the first layer.
    inputs : Vec<usize>,
    /// How many groups it reads from each of them, and how many it writes.
    from : usize,
    groups : usize,
    /// Whether it takes the positive and the negative numbers apart, each with
    /// its own weights. Only the picture is read as it is.
    apart : bool,
    /// How far away the pixels are that it reads: 0 or 1.
    reach : i32,
    /// In the order of `shader`.
    weights : Vec<[f32; 16]>,
    /// Is added to each group.
    start : Vec<[f32; 4]>,
}

/// One product in the text of a network.
struct Product {
    to : usize,
    input : usize,
    group : usize,
    negative : bool,
    x : i32,
    y : i32,
    weights : [f32; 16],
}

/// The numbers between the first bracket and the next closing one.
fn numbers<const N : usize>(text : &str) -> Option<[f32; N]> {
    let (list, _) = text.split_once('(')?.1.split_once(')')?;
    let list : Vec<f32> = list.split(',').map(|number| number.trim().parse().ok()).collect::<Option<_>>()?;
    list.try_into().ok()
}

/// The layers in the text of a network. None if it is not built as expected.
fn layers(text : &str) -> Option<Vec<Layer>> {
    let mut layers : Vec<Layer> = Vec::new();
    let mut products : Vec<Vec<Product>> = Vec::new();
    // Each part of the file is a shader for one group
    for part in text.split("//!DESC").skip(1) {
        let Some(saved) = part.lines().find_map(|line| line.strip_prefix("//!SAVE ")) else { continue };
        // The last part, which puts the picture together, is network.wgsl here
        let Some((name, _)) = saved.split_once(GROUP) else { continue };
        if layers.last().is_none_or(|layer| layer.name != name) {
            layers.push(Layer { name : name.into(), ..Layer::default() });
            products.push(Vec::new());
        }
        let (layer, before) = layers.split_last_mut()?;
        let products = products.last_mut()?;
        let mut sources = Vec::new();
        for line in part.lines() {
            if let Some(source) = line.strip_prefix("#define ") {
                // Like `go_1(x_off, y_off) (max(-(conv2d_tf1_texOff(...`
                let (start, _) = source.split_once("_tex")?;
                let (rest, texture) = start.rsplit_once('(')?;
                let (input, group) = match texture.split_once(GROUP) {
                    Some((name, "")) => (before.iter().position(|layer| layer.name == name)? + 1, 0),
                    Some((name, group)) => (before.iter().position(|layer| layer.name == name)? + 1, group.parse().ok()?),
                    None if texture == PICTURE => (0, 0),
                    None => return None,
                };
                if !layer.inputs.contains(&input) {
                    layer.inputs.push(input);
                }
                layer.apart = rest.contains("max(");
                layer.from = layer.from.max(group + 1);
                let place = layer.inputs.iter().position(|known| *known == input)?;
                sources.push((source.split(['(', ' ']).next()?, place, group, rest.contains("max(-")));
            } else if let Some((_, product)) = line.split_once("mat4") {
                // Like `mat4(...) * go_1(-1.0, 0.0);` or `mat4(...) * g_1;`
                let (_, factor) = product.split_once(" * ")?;
                let &(_, input, group, negative) = sources.iter().find(|(name, ..)| factor.split(['(', ';']).next() == Some(name))?;
                let [x, y] = if factor.contains('(') { numbers(factor)?.map(|way : f32| way as i32) } else { [0; 2] };
                layer.reach = layer.reach.max(x.abs()).max(y.abs());
                products.push(Product { to : layer.groups, input, group, negative, x, y, weights : numbers(product)? });
            } else if let Some((_, start)) = line.split_once("result += vec4") {
                layer.start.push(numbers(start)?);
            }
        }
        layer.groups += 1;
    }
    for (layer, products) in layers.iter_mut().zip(products) {
        let mut weights = vec![[0.0; 16]; layer.places().count() * layer.groups];
        for product in products {
            let place = (product.y, product.x, product.input, product.group, product.negative);
            let place = layer.places().position(|other| other == place)?;
            weights[place * layer.groups + product.to] = product.weights;
        }
        layer.weights = weights;
    }
    layers.iter().all(|layer| layer.start.len() == layer.groups).then_some(layers)
}

impl Layer {
    /// Everything that is read for one pixel: its way down and to the right, the
    /// place in `inputs`, the group, and whether it is the negative part.
    fn places(&self) -> impl Iterator<Item = (i32, i32, usize, usize, bool)> + use<> {
        let (reach, inputs, from, apart) = (self.reach, self.inputs.len(), self.from, self.apart);
        let ways = (-reach..=reach).flat_map(move |y| (-reach..=reach).map(move |x| (y, x)));
        let groups = move |(y, x)| (0..inputs).flat_map(move |input| (0..from).map(move |group| (y, x, input, group)));
        ways.flat_map(groups).flat_map(move |(y, x, input, group)| (0..=apart as u8).map(move |n| (y, x, input, group, n == 1)))
    }

    /// The program for the graphics card. It has no loops, so that the weights
    /// are at places that are known in advance.
    fn shader(&self) -> String {
        let mut text = format!(
            "@group(0) @binding(0) var<uniform> weights : array<mat4x4f, {}>;\n\
             @group(0) @binding(1) var<uniform> start : array<vec4f, {}>;\n\
             @group(0) @binding(2) var result : texture_storage_2d_array<rgba16float, write>;\n",
            self.weights.len(),
            self.groups,
        );
        for n in 0..self.inputs.len() {
            text += &format!("@group(0) @binding({}) var input{n} : texture_2d_array<f32>;\n", n + 3);
        }
        text += &format!("@compute @workgroup_size({SQUARE}, {SQUARE})\nfn layer(@builtin(global_invocation_id) id : vec3u) {{\n");
        text += "let last = vec2i(textureDimensions(result)) - 1;\nlet at = vec2i(id.xy);\nif any(at > last) { return; }\nvar read : vec4f;\n";
        (0..self.groups).for_each(|to| text += &format!("var sum{to} = start[{to}];\n"));
        for (n, (y, x, input, group, negative)) in self.places().enumerate() {
            if !negative {
                text += &format!("read = textureLoad(input{input}, clamp(at + vec2i({x}, {y}), vec2i(0), last), {group}, 0);\n");
            }
            let factor = match (self.apart, negative) {
                (false, _) => "read",
                (true, false) => "max(read, vec4f(0))",
                (true, true) => "max(-read, vec4f(0))",
            };
            (0..self.groups).for_each(|to| text += &format!("sum{to} += weights[{}] * {factor};\n", n * self.groups + to));
        }
        (0..self.groups).for_each(|to| text += &format!("textureStore(result, at, {to}, sum{to});\n"));
        text + "}\n"
    }
}

/// A network that is ready for the graphics card, for pictures of any size.
pub struct Network {
    layers : Vec<Layer>,
    /// For each layer: the program, the weights, and what is added to them.
    parts : Vec<(ComputePipeline, [Buffer; 2])>,
    last : ComputePipeline,
    blend : Sampler,
}

impl Network {
    /// `text` is `LARGE` or `SMALL`.
    pub fn new(device : &Device, queue : &Queue, text : &str) -> Network {
        let layers = layers(text).expect("the files of the networks never change");
        let mut known : Vec<(String, ComputePipeline)> = Vec::new();
        let parts = layers.iter().map(|layer| {
            let text = layer.shader();
            // Most layers only differ in their weights
            let program = known.iter().find(|(other, _)| *other == text).map(|(_, program)| program.clone());
            let program = program.unwrap_or_else(|| pipeline(device, &text));
            known.push((text, program.clone()));
            let numbers = |list : &[f32]| {
                let bytes : Vec<u8> = list.iter().flat_map(|number| number.to_le_bytes()).collect();
                let usage = BufferUsages::UNIFORM | BufferUsages::COPY_DST;
                let buffer = device.create_buffer(&BufferDescriptor { label : None, size : bytes.len() as u64, usage, mapped_at_creation : false });
                queue.write_buffer(&buffer, 0, &bytes);
                buffer
            };
            (program, [numbers(layer.weights.as_flattened()), numbers(layer.start.as_flattened())])
        });
        let parts = parts.collect();
        let blend = device.create_sampler(&SamplerDescriptor { mag_filter : FilterMode::Linear, ..Default::default() });
        Network { layers, parts, last : pipeline(device, include_str!("network.wgsl")), blend }
    }

    /// Gets everything ready to draw `picture` again and again.
    pub fn prepare(&self, device : &Device, picture : &Texture) -> Work {
        let (width, height) = (picture.width(), picture.height());
        let of = |texture : &Texture, dimension| texture.create_view(&TextureViewDescriptor { dimension : Some(dimension), ..Default::default() });
        let mut views = vec![of(picture, TextureViewDimension::D2Array)];
        let mut steps = Vec::new();
        for (layer, (program, buffers)) in self.layers.iter().zip(&self.parts) {
            let result = of(&texture(device, NUMBERS, (width, height), layer.groups as u32), TextureViewDimension::D2Array);
            let mut resources = buffers.each_ref().map(|buffer| buffer.as_entire_binding()).to_vec();
            resources.push(BindingResource::TextureView(&result));
            resources.extend(layer.inputs.iter().map(|input| BindingResource::TextureView(&views[*input])));
            steps.push((program.clone(), bind(device, program, resources), [width, height]));
            views.push(result);
        }
        let result = texture(device, COLORS, (2 * width, 2 * height), 1);
        let [to, from] = [&result, picture].map(|texture| of(texture, TextureViewDimension::D2));
        let resources = vec![
            BindingResource::TextureView(&to),
            BindingResource::TextureView(&from),
            BindingResource::Sampler(&self.blend),
            BindingResource::TextureView(&views[self.layers.len()]),
        ];
        steps.push((self.last.clone(), bind(device, &self.last, resources), [2 * width, 2 * height]));
        Work { steps, result }
    }
}

/// A network with the textures for one picture.
pub struct Work {
    /// Program, what it reads and writes, and the size of the result.
    steps : Vec<(ComputePipeline, BindGroup, [u32; 2])>,
    /// The picture in twice the size.
    pub result : Texture,
}

impl Work {
    pub fn run(&self, encoder : &mut CommandEncoder) {
        let mut pass = encoder.begin_compute_pass(&Default::default());
        for (program, bindings, size) in &self.steps {
            let [width, height] = size.map(|size| size.div_ceil(SQUARE));
            pass.set_pipeline(program);
            pass.set_bind_group(0, bindings, &[]);
            pass.dispatch_workgroups(width, height, 1);
        }
    }
}

fn pipeline(device : &Device, text : &str) -> ComputePipeline {
    device.create_compute_pipeline(&ComputePipelineDescriptor {
        label : None,
        layout : None, // as the shader says
        module : &gpu::shader(device, text),
        entry_point : None,
        compilation_options : Default::default(),
        cache : None,
    })
}

/// The resources get the numbers 0, 1, 2 and so on.
fn bind(device : &Device, program : &ComputePipeline, resources : Vec<BindingResource>) -> BindGroup {
    let entries : Vec<_> = resources.into_iter().zip(0..).map(|(resource, binding)| BindGroupEntry { binding, resource }).collect();
    device.create_bind_group(&BindGroupDescriptor { label : None, layout : &program.get_bind_group_layout(0), entries : &entries })
}

/// A picture that one shader writes and others read.
fn texture(device : &Device, format : TextureFormat, (width, height) : (u32, u32), layers : u32) -> Texture {
    device.create_texture(&TextureDescriptor {
        label : None,
        size : Extent3d { width, height, depth_or_array_layers : layers },
        mip_level_count : 1,
        sample_count : 1,
        dimension : TextureDimension::D2,
        format,
        usage : TextureUsages::TEXTURE_BINDING | TextureUsages::STORAGE_BINDING | TextureUsages::COPY_SRC,
        view_formats : &[],
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gpu::tests::{colors, painter};

    /// Draws a picture in twice the size. None without a graphics card.
    fn enlarged(network : &str, size : (u32, u32), color : impl Fn(u32, u32) -> [u8; 3]) -> Option<Vec<[u8; 4]>> {
        let painter = painter();
        let painter = painter.as_ref()?;
        let (device, queue) = painter.card();
        let picture = device.create_texture(&TextureDescriptor {
            label : None,
            size : Extent3d { width : size.0, height : size.1, depth_or_array_layers : 1 },
            mip_level_count : 1,
            sample_count : 1,
            dimension : TextureDimension::D2,
            format : COLORS,
            usage : TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST,
            view_formats : &[],
        });
        let bytes : Vec<u8> = (0..size.1).flat_map(|y| (0..size.0).map(move |x| (x, y))).flat_map(|(x, y)| {
            let [r, g, b] = color(x, y);
            [r, g, b, 255]
        }).collect();
        let rows = TexelCopyBufferLayout { offset : 0, bytes_per_row : Some(size.0 * 4), rows_per_image : None };
        queue.write_texture(picture.as_image_copy(), &bytes, rows, picture.size());
        let work = Network::new(device, queue, network).prepare(device, &picture);
        let mut encoder = device.create_command_encoder(&Default::default());
        work.run(&mut encoder);
        queue.submit([encoder.finish()]);
        Some(colors(painter, &work.result, 0))
    }

    /// Both files are read completely: every layer has all of its weights, and
    /// they are not all zero.
    #[test]
    fn all_layers() {
        for (text, wanted) in [(LARGE, vec![(1, 3); 7]), (SMALL, vec![(1, 2); 3])] {
            let layers = layers(text).unwrap();
            let last = layers.last().unwrap();
            assert_eq!((last.groups, last.apart), (3, true));
            assert_eq!(layers[..layers.len() - 1].iter().map(|layer| (layer.reach, layer.groups)).collect::<Vec<_>>(), wanted);
            assert!(!layers[0].apart && layers[0].inputs == [0]);
            assert!(layers[1..].iter().all(|layer| layer.weights.iter().all(|weights| weights.iter().any(|number| *number != 0.0))));
        }
        // The last layer of the large one reads five others, without neighbours
        let layers = layers(LARGE).unwrap();
        assert_eq!((&layers[7].inputs[..], layers[7].reach), (&[3, 4, 5, 6, 7][..], 0));
        assert!(super::layers("//!DESC\n//!SAVE conv2d_tf\n#define go_0(x_off, y_off) (max((other_tf_texOff(").is_none());
    }

    /// An even area keeps its color, and a slanted edge is much closer to the
    /// real one than in a mix of the nearest pixels.
    #[test]
    fn drawings_keep_their_shape() {
        const SIZE : u32 = 64;
        for network in [LARGE, SMALL] {
            let Some(even) = enlarged(network, (SIZE, SIZE), |_, _| [200, 120, 40]) else { return };
            assert!(even.iter().all(|color| (0..3).all(|n| color[n].abs_diff([200, 120, 40][n]) <= 6)), "{:?}", even[0]);

            let is_white = |x : f32, y : f32| (y - 30.0) > (x - 32.0) * 0.4;
            // How much of a pixel is white
            let share = |x : u32, y : u32, size : f32| {
                let part = |n : u32| (n as f32 + 0.5) / 8.0;
                (0..64).filter(|n| is_white((x as f32 + part(n % 8)) * size, (y as f32 + part(n / 8)) * size)).count() as f32 / 64.0
            };
            let small = |x : u32, y : u32| share(x, y, 1.0);
            let drawn = enlarged(network, (SIZE, SIZE), |x, y| [(small(x, y) * 255.0) as u8; 3]).unwrap();
            let mix = |x : u32, y : u32| {
                let near = |n : u32| (n / 2, if n.is_multiple_of(2) { n / 2 - 1 } else { n / 2 + 1 });
                let ((x, far_x), (y, far_y)) = (near(x), near(y));
                (9.0 * small(x, y) + 3.0 * small(far_x, y) + 3.0 * small(x, far_y) + small(far_x, far_y)) / 16.0
            };
            let (mut network_is_off, mut mix_is_off) = (0.0, 0.0);
            for (y, x) in (8..120).flat_map(|y| (8..120).map(move |x| (y, x))) {
                let wanted = share(x, y, 0.5);
                network_is_off += (drawn[(y * 2 * SIZE + x) as usize][0] as f32 / 255.0 - wanted).abs();
                mix_is_off += (mix(x, y) - wanted).abs();
            }
            assert!(network_is_off < mix_is_off * 0.75, "{network_is_off} {mix_is_off}");
        }
    }
}
