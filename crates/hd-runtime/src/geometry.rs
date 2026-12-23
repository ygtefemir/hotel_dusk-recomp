//! The first half of the 3D hardware: reads commands, moves vertices to the
//! screen and collects polygons. raster.rs draws them. Source: GBATEK, "DS 3D
//! Geometry Commands" and the chapters after it.

use std::collections::{BTreeSet, VecDeque};

/// 4x4 numbers with 12 bits after the point, row by row. Vectors are rows and
/// stand on the left side of a multiplication.
type Matrix = [i32; 16];
const ONE : i32 = 1 << 12;
const IDENTITY : Matrix = [ONE, 0, 0, 0, 0, ONE, 0, 0, 0, 0, ONE, 0, 0, 0, 0, ONE];

fn dot(pairs : impl Iterator<Item = (i32, i32)>) -> i64 {
    pairs.fold(0, |sum : i64, (a, b)| sum.wrapping_add(a as i64 * b as i64))
}

fn multiply(a : &Matrix, b : &Matrix) -> Matrix {
    std::array::from_fn(|n| (dot((0..4).map(|k| (a[n / 4 * 4 + k], b[k * 4 + n % 4]))) >> 12) as i32)
}

fn transform(vector : [i32; 4], matrix : &Matrix) -> [i32; 4] {
    std::array::from_fn(|n| (dot((0..4).map(|k| (vector[k], matrix[k * 4 + n]))) >> 12) as i32)
}

/// Three signed numbers of 10 bits each.
fn unpack10(value : u32) -> [i32; 3] {
    [22, 12, 2].map(|shift| (value << shift) as i32 >> 22)
}

fn halves(value : u32) -> [i32; 2] {
    [value as i16 as i32, (value >> 16) as i16 as i32]
}

/// Number of parameters, None for commands that do not exist.
fn parameter_count(command : u8) -> Option<usize> {
    Some(match command {
        0x11 | 0x15 | 0x41 => 0,
        0x10 | 0x12..=0x14 | 0x20..=0x22 | 0x24..=0x2B | 0x30..=0x33 | 0x40 | 0x50 | 0x60 | 0x72 => 1,
        0x23 | 0x71 => 2,
        0x1B | 0x1C | 0x70 => 3,
        0x1A => 9,
        0x17 | 0x19 => 12,
        0x16 | 0x18 => 16,
        0x34 => 32,
        _ => return None,
    })
}

/// A corner before it is on the screen.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Vertex {
    /// x, y, z and w; what the camera sees lies between -w and w.
    place : [i32; 4],
    /// Red, green and blue with 6 bits, texture position with 4 bits after
    /// the point.
    values : [i32; 5],
}

/// A corner on the screen.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Corner {
    pub x : i64,
    pub y : i64,
    /// The same place before it was rounded down to a whole pixel, for large
    /// pictures.
    pub exact : [f32; 2],
    /// 0 is closest, 0xFFFFFF most distant.
    pub depth : i64,
    /// Distance from the camera, scaled to at most 24 bits.
    pub w : i64,
    pub values : [i64; 5],
}

pub struct Polygon {
    pub corners : Vec<Corner>,
    /// Seen from its edge: drawn as a line.
    pub thin : bool,
    /// POLYGON_ATTR, TEXIMAGE_PARAM and PLTT_BASE.
    pub attributes : u32,
    pub texture : u32,
    pub palette : u32,
}

/// The polygons of one picture.
#[derive(Default)]
pub struct Scene {
    pub polygons : Vec<Polygon>,
    /// Translucent polygons stay in the order of the game.
    pub manual_order : bool,
    pub depth_is_w : bool,
}

pub struct Geometry {
    /// Commands of the last FIFO word that are not complete, next one lowest.
    packed : u32,
    parameters : Vec<u32>,
    /// Commands that came while the engine waits for the end of the picture.
    queue : VecDeque<(u8, Vec<u32>)>,
    /// Parameter of SWAP_BUFFERS while waiting.
    swap : Option<u32>,
    /// Bits 30-31 of GXSTAT.
    interrupt_mode : u32,

    mode : u32,
    projection : Matrix,
    position : Matrix,
    direction : Matrix,
    texture_matrix : Matrix,
    /// Position and projection in one step.
    clip : Matrix,
    saved_projection : Matrix,
    saved_texture : Matrix,
    saved : [(Matrix, Matrix); 32],
    level : u32,
    projection_level : u32,
    stack_error : bool,

    /// POLYGON_ATTR counts from the next BEGIN_VTXS on.
    next_attributes : u32,
    attributes : u32,
    texture : u32,
    palette : u32,
    color : [i32; 3],
    /// As the game gave it, and after the texture matrix.
    texture_source : [i32; 2],
    texture_place : [i32; 2],
    vertex : [i32; 3],
    primitive : u32,
    corners : Vec<Vertex>,
    /// The next triangle of a strip has its corners the other way round.
    turned : bool,
    /// x and y of the lower left and the upper right corner.
    viewport : [i64; 4],
    pub one_dot_depth : u32,

    box_visible : bool,
    position_result : [i32; 4],
    direction_result : [i32; 3],

    building : Scene,
    pub ready : Scene,
    notes : BTreeSet<&'static str>,
}

impl Default for Geometry {
    fn default() -> Geometry {
        Geometry {
            packed : 0,
            parameters : Vec::new(),
            queue : VecDeque::new(),
            swap : None,
            interrupt_mode : 0,
            mode : 0,
            projection : IDENTITY,
            position : IDENTITY,
            direction : IDENTITY,
            texture_matrix : IDENTITY,
            clip : IDENTITY,
            saved_projection : IDENTITY,
            saved_texture : IDENTITY,
            saved : [(IDENTITY, IDENTITY); 32],
            level : 0,
            projection_level : 0,
            stack_error : false,
            next_attributes : 0,
            attributes : 0,
            texture : 0,
            palette : 0,
            color : [63; 3],
            texture_source : [0; 2],
            texture_place : [0; 2],
            vertex : [0; 3],
            primitive : 0,
            corners : Vec::new(),
            turned : false,
            viewport : [0, 0, 255, 191],
            one_dot_depth : 0x7FFF,
            box_visible : false,
            position_result : [0; 4],
            direction_result : [0; 3],
            building : Scene::default(),
            ready : Scene::default(),
            notes : BTreeSet::new(),
        }
    }
}

impl Geometry {
    /// Says once that the game uses something we do not have.
    pub fn note(&mut self, what : &'static str) {
        if self.notes.insert(what) {
            eprintln!("3D: {what} henüz yok");
        }
    }

    /// A word for GXFIFO: up to four commands, or a parameter of them.
    pub fn write_fifo(&mut self, word : u32) {
        if self.packed == 0 {
            self.packed = word;
        } else {
            self.parameters.push(word);
        }
        while self.packed != 0 {
            let command = self.packed as u8;
            let count = parameter_count(command);
            if self.parameters.len() < count.unwrap_or(0) {
                return;
            }
            self.packed >>= 8;
            let parameters = std::mem::take(&mut self.parameters);
            if count.is_some() {
                self.execute(command, parameters);
            }
        }
    }

    /// A word for the port of a command.
    pub fn write_port(&mut self, command : u8, word : u32) {
        match parameter_count(command) {
            None => {}
            Some(0) => self.execute(command, Vec::new()),
            Some(_) => {
                if self.packed == 0 {
                    self.packed = command as u32;
                }
                self.write_fifo(word);
            }
        }
    }

    fn execute(&mut self, command : u8, parameters : Vec<u32>) {
        if self.swap.is_some() {
            self.queue.push_back((command, parameters));
        } else {
            self.run(command, &parameters);
        }
    }

    /// The picture is over: a finished scene is ready to be drawn.
    pub fn vblank(&mut self) {
        let Some(parameter) = self.swap.take() else { return };
        let next = Scene { polygons : Vec::new(), manual_order : parameter & 1 == 1, depth_is_w : parameter & 2 != 0 };
        self.ready = std::mem::replace(&mut self.building, next);
        while self.swap.is_none() && let Some((command, parameters)) = self.queue.pop_front() {
            self.run(command, &parameters);
        }
    }

    fn queued(&self) -> usize {
        self.queue.iter().map(|(_, parameters)| parameters.len().max(1)).sum()
    }

    /// GXSTAT. The queue can grow longer here than on the DS, where the CPU
    /// has to wait instead.
    pub fn status(&self) -> u32 {
        let queued = self.queued().min(256) as u32;
        (self.box_visible as u32) << 1
            | (self.level & 0x1F) << 8
            | (self.projection_level & 1) << 13
            | (self.stack_error as u32) << 15
            | queued << 16
            | ((queued < 128) as u32) << 25
            | ((queued == 0) as u32) << 26
            | (self.swap.is_some() as u32) << 27
            | self.interrupt_mode << 30
    }

    pub fn write_status(&mut self, value : u32) {
        if value >> 15 & 1 == 1 {
            self.stack_error = false;
            self.projection_level = 0;
        }
        self.interrupt_mode = value >> 30;
    }

    /// Whether the FIFO asks for an interrupt; it does so as long as its
    /// condition is true.
    pub fn wants_interrupt(&self) -> bool {
        match self.interrupt_mode {
            1 => self.queued() < 128,
            2 => self.queue.is_empty(),
            _ => false,
        }
    }

    /// The registers for reading, by offset from 0x04000000.
    pub fn read(&self, offset : u32) -> u32 {
        let n = (offset & 0x3F) as usize / 4;
        match offset & !3 {
            0x600 => self.status(),
            0x604 => {
                let corners : usize = self.building.polygons.iter().map(|polygon| polygon.corners.len()).sum();
                (corners.min(6144) << 16 | self.building.polygons.len().min(2048)) as u32
            }
            0x620..0x630 => self.position_result[n - 8] as u32,
            0x630 => self.direction_result[0] as u32 & 0xFFFF | (self.direction_result[1] as u32) << 16,
            0x634 => self.direction_result[2] as u32 & 0xFFFF,
            0x640..0x680 => self.clip[n] as u32,
            0x680..0x6A4 => self.direction[n / 3 * 4 + n % 3] as u32,
            _ => 0,
        }
    }

    fn run(&mut self, command : u8, parameters : &[u32]) {
        let first = parameters.first().copied().unwrap_or(0);
        match command {
            0x10 => self.mode = first & 3,
            0x11..=0x14 => self.stack(command, first),
            0x15..=0x1C => self.matrix(command, parameters),
            0x20 => self.color = color(first),
            0x21 => self.normal(unpack10(first)),
            0x22 => {
                self.texture_source = halves(first);
                self.texture_place = self.texture_source;
                if self.texture >> 30 == 1 {
                    let [s, t] = self.texture_source;
                    self.texture_place = self.on_texture([s, t, 1, 1], 12, [0, 0]);
                }
            }
            0x23..=0x28 => self.add_vertex(command, parameters),
            0x29 => self.next_attributes = first,
            0x2A => self.texture = first,
            0x2B => self.palette = first & 0x1FFF,
            0x30 if first >> 15 & 1 == 1 => self.color = color(first),
            0x30..=0x34 | 0x41 => {} // light, which `normal` does not use
            0x40 => {
                self.attributes = self.next_attributes;
                self.primitive = first & 3;
                self.corners.clear();
                self.turned = false;
            }
            0x50 => self.swap = Some(first),
            0x60 => self.viewport = first.to_le_bytes().map(|value| value as i64),
            0x70 => self.box_visible = self.test_box(parameters),
            0x71 => {
                let ([x, y], [z, _]) = (halves(first), halves(parameters[1]));
                self.vertex = [x, y, z];
                self.position_result = transform([x, y, z, ONE], &self.clip);
            }
            0x72 => {
                // 9 bits after the point become 12
                let [x, y, z] = unpack10(first).map(|value| value << 3);
                let [x, y, z, _] = transform([x, y, z, 0], &self.direction);
                self.direction_result = [x, y, z].map(|value| value << 19 >> 19);
            }
            _ => {}
        }
    }

    /// The commands that save matrices and bring them back.
    fn stack(&mut self, command : u8, parameter : u32) {
        let store = command & 1 == 1;
        if self.mode == 0 || self.mode == 3 {
            let (current, saved) = match self.mode {
                0 => (&mut self.projection, &mut self.saved_projection),
                _ => (&mut self.texture_matrix, &mut self.saved_texture),
            };
            if store { *saved = *current } else { *current = *saved }
            if self.mode == 0 && command <= 0x12 {
                self.stack_error |= (self.projection_level == 1) == store;
                self.projection_level ^= 1;
            }
        } else {
            let offset = (parameter << 26) as i32 >> 26;
            let place = match command {
                0x11 => self.level,
                0x12 => self.level.wrapping_sub(offset as u32) & 63,
                _ => parameter & 31,
            };
            self.stack_error |= place >= 31;
            let saved = &mut self.saved[place as usize & 31];
            if store { *saved = (self.position, self.direction) } else { (self.position, self.direction) = *saved }
            match command {
                0x11 => self.level = (place + 1) & 63,
                0x12 => self.level = place,
                _ => {}
            }
        }
        self.clip = multiply(&self.position, &self.projection);
    }

    /// The commands that change the current matrix.
    fn matrix(&mut self, command : u8, parameters : &[u32]) {
        let mut given = parameters.iter().map(|&value| value as i32);
        let mut matrix = IDENTITY;
        // Which fields the parameters fill
        let fields : &[usize] = match command {
            0x16 | 0x18 => &[0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15],
            0x17 | 0x19 => &[0, 1, 2, 4, 5, 6, 8, 9, 10, 12, 13, 14],
            0x1A => &[0, 1, 2, 4, 5, 6, 8, 9, 10],
            0x1B => &[0, 5, 10],
            0x1C => &[12, 13, 14],
            _ => &[],
        };
        fields.iter().for_each(|&field| matrix[field] = given.next().unwrap());
        let load = command <= 0x17;
        let apply = |current : &mut Matrix| *current = if load { matrix } else { multiply(&matrix, current) };
        match self.mode {
            0 => apply(&mut self.projection),
            3 => apply(&mut self.texture_matrix),
            _ => {
                apply(&mut self.position);
                if self.mode == 2 && command != 0x1B {
                    apply(&mut self.direction);
                }
            }
        }
        self.clip = multiply(&self.position, &self.projection);
    }

    /// Sends a vector through the texture matrix. `shift` brings the result to
    /// 4 bits after the point.
    fn on_texture(&self, vector : [i32; 4], shift : u32, add : [i32; 2]) -> [i32; 2] {
        [0, 1].map(|n| {
            let sum = dot((0..4).map(|k| (vector[k], self.texture_matrix[k * 4 + n])));
            ((sum >> shift) as i32).wrapping_add(add[n]) as i16 as i32
        })
    }

    fn normal(&mut self, [x, y, z] : [i32; 3]) {
        if self.texture >> 30 == 2 {
            self.texture_place = self.on_texture([x, y, z, 0], 17, self.texture_source);
        }
        if self.attributes & 0xF != 0 {
            self.note("ışık");
        }
    }

    fn add_vertex(&mut self, command : u8, parameters : &[u32]) {
        let [a, b] = halves(parameters[0]);
        let [x, y, z] = self.vertex;
        self.vertex = match command {
            0x23 => [a, b, halves(parameters[1])[0]],
            0x24 => unpack10(parameters[0]).map(|value| value << 6),
            0x25 => [a, b, z],
            0x26 => [a, y, b],
            0x27 => [x, a, b],
            _ => {
                let [dx, dy, dz] = unpack10(parameters[0]);
                [x + dx, y + dy, z + dz].map(|value| value as i16 as i32)
            }
        };
        let [x, y, z] = self.vertex;
        if self.texture >> 30 == 3 {
            self.texture_place = self.on_texture([x, y, z, 0], 20, self.texture_source);
        }
        let ([r, g, b], [s, t]) = (self.color, self.texture_place);
        self.corners.push(Vertex { place : transform([x, y, z, ONE], &self.clip), values : [r, g, b, s, t] });
        self.finish_polygon();
    }

    /// Takes a polygon out of the list as soon as it has all corners, brought
    /// into the order they have around it.
    fn finish_polygon(&mut self) {
        let corners = &self.corners;
        let (order, keep) : (&[usize], usize) = match (self.primitive, corners.len()) {
            (0, 3) => (&[0, 1, 2], 0),
            (1, 4) => (&[0, 1, 2, 3], 0),
            (2, 3) if self.turned => (&[1, 0, 2], 2),
            (2, 3) => (&[0, 1, 2], 2),
            (3, 4) => (&[0, 1, 3, 2], 2),
            _ => return,
        };
        let polygon : Vec<Vertex> = order.iter().map(|&n| corners[n]).collect();
        self.corners.drain(..corners.len() - keep);
        self.turned = !self.turned;
        self.add_polygon(polygon);
    }

    fn add_polygon(&mut self, vertices : Vec<Vertex>) {
        let facing = facing(&vertices);
        let shown = match facing.signum() {
            0 => true,
            1 => self.attributes >> 7 & 1 == 1,
            _ => self.attributes >> 6 & 1 == 1,
        };
        let too_far = self.attributes >> 12 & 1 == 0 && vertices.iter().any(|vertex| vertex.place[2] > vertex.place[3]);
        if !shown || too_far {
            return;
        }
        let vertices = clip(vertices);
        // Nothing can be divided by w = 0: such a corner is at the camera
        if vertices.len() < 3 || vertices.iter().any(|vertex| vertex.place[3] <= 0) {
            return;
        }
        let largest = vertices.iter().map(|vertex| vertex.place[3]).max().unwrap();
        let shift = 8_u32.saturating_sub(largest.leading_zeros());
        let corners : Vec<Corner> = vertices.iter().map(|vertex| self.corner(vertex, shift)).collect();
        let size = |of : fn(&Corner) -> i64| {
            corners.iter().map(of).max().unwrap() - corners.iter().map(of).min().unwrap()
        };
        let (width, height) = (size(|corner| corner.x), size(|corner| corner.y));
        // The register has 3 bits after the point, w has 12
        let near = vertices.iter().any(|vertex| vertex.place[3] >> 9 <= self.one_dot_depth as i32);
        if (width, height) == (0, 0) && self.attributes >> 13 & 1 == 0 && !near {
            return;
        }
        self.building.polygons.push(Polygon {
            corners,
            thin : facing == 0 || width == 0 || height == 0,
            attributes : self.attributes,
            texture : self.texture,
            palette : self.palette,
        });
    }

    /// GBATEK, "DS 3D Polygon Definitions by Vertices"; our lines count from
    /// the top of the screen, those of the viewport from the bottom.
    fn corner(&self, vertex : &Vertex, shift : u32) -> Corner {
        let [x, y, z, w] = vertex.place.map(|value| value as i64);
        let [left, bottom, right, top] = self.viewport;
        let depth = match self.building.depth_is_w {
            true => w.min(0xFF_FFFF),
            // 15 bits like CLEAR_DEPTH, and in front of it. GBATEK does not say
            // how the DS calculates this
            false => (z + w) * 0x7FFF / (2 * w) * 0x200,
        };
        let (across, down) = ((x + w) * (right - left + 1), (w - y) * (top - bottom + 1));
        let exact = |way : i64, start : i64| (way as f64 / (2 * w) as f64 + start as f64) as f32;
        Corner {
            x : across / (2 * w) + left,
            y : down / (2 * w) + 191 - top,
            exact : [exact(across, left), exact(down, 191 - top)],
            depth,
            w : (w >> shift).max(1),
            values : vertex.values.map(|value| value as i64),
        }
    }

    /// Whether a side of a box can be seen.
    fn test_box(&self, parameters : &[u32]) -> bool {
        let [[x, y], [z, width], [height, depth]] = [0, 1, 2].map(|n| halves(parameters[n]));
        let corner = |n : usize| {
            let end = |bit : usize, start : i32, size : i32| if n >> bit & 1 == 1 { start + size } else { start };
            let place = [end(0, x, width), end(1, y, height), end(2, z, depth), ONE];
            Vertex { place : transform(place, &self.clip), values : [0; 5] }
        };
        let sides = [[0, 1, 3, 2], [4, 5, 7, 6], [0, 1, 5, 4], [2, 3, 7, 6], [0, 2, 6, 4], [1, 3, 7, 5]];
        sides.iter().any(|side| !clip(side.map(corner).to_vec()).is_empty())
    }
}

/// From 5 to 6 bits for each of red, green and blue.
fn color(value : u32) -> [i32; 3] {
    crate::video::rgb(value as u16).map(|value| value as i32)
}

/// Positive if the corners go around anti-clockwise on the screen, which is
/// the front; 0 if the polygon is only a line.
fn facing(vertices : &[Vertex]) -> i128 {
    let at = |n : usize| {
        let [x, y, _, w] = vertices[n].place.map(|value| value as i128);
        [x, y, w]
    };
    let [ax, ay, aw] = at(0);
    let triangle = |n : usize| {
        let ([bx, by, bw], [cx, cy, cw]) = (at(n), at(n + 1));
        ax * (by * cw - bw * cy) - ay * (bx * cw - bw * cx) + aw * (bx * cy - by * cx)
    };
    (1..vertices.len() - 1).map(triangle).sum()
}

/// Cuts off what lies outside of the view on each of its six sides.
fn clip(mut vertices : Vec<Vertex>) -> Vec<Vertex> {
    for (axis, sign) in [(2, 1), (2, -1), (0, 1), (0, -1), (1, 1), (1, -1)] {
        let distance = |vertex : &Vertex| vertex.place[3] as i64 - sign * vertex.place[axis] as i64;
        // Both numbers are rounded; one unit between them would leave the last
        // line or column of the screen empty
        let at_border = |mut vertex : Vertex| {
            vertex.place[axis] = sign as i32 * vertex.place[3];
            vertex
        };
        let mut result = Vec::with_capacity(vertices.len() + 1);
        for (n, vertex) in vertices.iter().enumerate() {
            let next = &vertices[(n + 1) % vertices.len()];
            let (here, there) = (distance(vertex), distance(next));
            if here >= 0 {
                result.push(*vertex);
            }
            // Always from inside to outside, so that neighbours get the same
            if here >= 0 && there < 0 {
                result.push(at_border(cut(vertex, next, here, there)));
            } else if here < 0 && there >= 0 {
                result.push(at_border(cut(next, vertex, there, here)));
            }
        }
        vertices = result;
    }
    vertices
}

/// The point between two vertices where the distance is 0.
fn cut(inside : &Vertex, outside : &Vertex, here : i64, there : i64) -> Vertex {
    let between = |a : i32, b : i32| {
        let way = (b as i128 - a as i128) * here as i128;
        (a as i128 + way / (here as i128 - there as i128)) as i32
    };
    Vertex {
        place : std::array::from_fn(|n| between(inside.place[n], outside.place[n])),
        values : std::array::from_fn(|n| between(inside.values[n], outside.values[n])),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const UNIT : u32 = 1 << 12;

    fn port(geometry : &mut Geometry, command : u8, words : &[u32]) {
        words.iter().for_each(|&word| geometry.write_port(command, word));
    }

    /// The clip matrix as the game reads it.
    fn matrix(geometry : &Geometry) -> [i32; 16] {
        std::array::from_fn(|n| geometry.read(0x640 + n as u32 * 4) as i32)
    }

    /// Commands packed into one word take their parameters in order; those
    /// without any run in between, and unknown ones take nothing.
    #[test]
    fn packed_commands() {
        let mut geometry = Geometry::default();
        // Matrix mode, identity, translation, push
        for word in [0x111C_1510, 1, 2 * UNIT, 0, 0] {
            geometry.write_fifo(word);
        }
        assert_eq!((matrix(&geometry)[12], geometry.status() >> 8 & 0x1F), (2 << 12, 1));
        for word in [0x0000_1599, 0x0000_1C00, 5, 6, 7] {
            geometry.write_fifo(word);
        }
        assert_eq!(matrix(&geometry)[12..], [5, 6, 7, 1 << 12]);
    }

    /// A matrix is applied before those that were there; the stack brings
    /// them back; a mistake is remembered until it is acknowledged.
    #[test]
    fn matrices_and_stack() {
        let mut geometry = Geometry::default();
        port(&mut geometry, 0x10, &[2]);
        port(&mut geometry, 0x1C, &[UNIT, 0, 0]);
        port(&mut geometry, 0x13, &[5]);
        port(&mut geometry, 0x1B, &[3 * UNIT, UNIT, UNIT]);
        port(&mut geometry, 0x1C, &[UNIT, 0, 0]);
        let found = matrix(&geometry);
        assert_eq!((found[0], found[12]), (3 << 12, 4 << 12));
        // Scaling leaves the matrix for directions alone
        assert_eq!(geometry.read(0x680), UNIT);
        port(&mut geometry, 0x14, &[5]);
        assert_eq!((matrix(&geometry)[12], geometry.status() >> 15 & 1), (1 << 12, 0));
        port(&mut geometry, 0x12, &[1]);
        assert_eq!(geometry.status() >> 8 & 0xFF, 0x9F);
        geometry.write_status(1 << 15);
        assert_eq!(geometry.status() >> 15 & 1, 0);
    }

    fn triangle(geometry : &mut Geometry) {
        port(geometry, 0x29, &[31 << 16 | 0xC0]);
        port(geometry, 0x40, &[0]);
        port(geometry, 0x23, &[0, 0, UNIT, 0, UNIT << 16, 0]);
    }

    /// After SWAP_BUFFERS the engine waits for the end of the picture. What
    /// comes meanwhile belongs to the next one.
    #[test]
    fn waits_for_the_end_of_the_picture() {
        let mut geometry = Geometry::default();
        triangle(&mut geometry);
        port(&mut geometry, 0x50, &[1]);
        assert_eq!(geometry.status() >> 26 & 3, 3);
        triangle(&mut geometry);
        assert_eq!((geometry.status() >> 26 & 3, geometry.status() >> 16 & 0x1FF), (2, 8));
        assert_eq!((geometry.ready.polygons.len(), geometry.read(0x604)), (0, 3 << 16 | 1));
        geometry.vblank();
        assert_eq!((geometry.status() >> 26 & 3, geometry.ready.polygons.len(), geometry.read(0x604)), (1, 1, 3 << 16 | 1));
        assert!(!geometry.ready.manual_order && geometry.building.manual_order);
        geometry.vblank(); // nothing new: the old scene stays
        assert_eq!(geometry.ready.polygons.len(), 1);
    }

    /// Strips share corners, and all their parts face the same way.
    #[test]
    fn strips() {
        for (kind, count) in [(2, 4), (3, 2)] {
            let mut geometry = Geometry::default();
            port(&mut geometry, 0x29, &[31 << 16 | 0x80]); // only the front
            port(&mut geometry, 0x40, &[kind]);
            for n in 0..3 {
                // Up and down, moving to the right
                port(&mut geometry, 0x25, &[(UNIT / 2) << 16 | (n * UNIT / 4), n * UNIT / 4]);
            }
            assert_eq!(geometry.building.polygons.len(), count, "{kind}");
        }
    }

    /// The four ways to get a texture position.
    #[test]
    fn texture_positions() {
        let mut geometry = Geometry::default();
        port(&mut geometry, 0x10, &[3]);
        port(&mut geometry, 0x1B, &[2 * UNIT, UNIT, UNIT]);
        let place = |geometry : &mut Geometry, mode : u32| {
            port(geometry, 0x2A, &[mode << 30]);
            port(geometry, 0x22, &[16 << 16 | 32]);
            port(geometry, 0x21, &[0x100]); // x = 1/2
            port(geometry, 0x25, &[UNIT / 4]);
            geometry.texture_place
        };
        // 32 and 16; twice as much; 1/2 and 1/4 times two, in 16ths, added
        assert_eq!([0, 1, 2, 3].map(|mode| place(&mut geometry, mode)), [[32, 16], [64, 16], [48, 16], [40, 16]]);
    }

    /// A tilted wall that covers the whole view reaches exactly to its four
    /// corners after the cut, whatever the numbers are.
    #[test]
    fn cut_at_the_border() {
        for n in 0..50 {
            let vertex = |x : i32, y : i32, w : i32| Vertex { place : [x, y, 0, w], values : [0; 5] };
            let (near, far) = (4097 + n * 37, 9001 + n * 101);
            let wall = clip(vec![vertex(-70001, 60013, near), vertex(-70001, -60013, near), vertex(90007, -80021, far), vertex(90007, 80021, far)]);
            assert_eq!(wall.len(), 4);
            assert!(wall.iter().all(|vertex| [0, 1].map(|n| vertex.place[n].abs()) == [vertex.place[3]; 2]), "{wall:?}");
        }
    }

    /// Boxes and points can be tested without drawing them.
    #[test]
    fn tests_for_the_game() {
        let mut geometry = Geometry::default();
        let mut seen = |x : i32| {
            port(&mut geometry, 0x70, &[x as u16 as u32, UNIT << 16, UNIT << 16 | UNIT]);
            geometry.status() >> 1 & 1
        };
        assert_eq!([seen(0), seen(-0x1800), seen(0x1800), seen(-0x2800)], [1, 1, 0, 0]);
        port(&mut geometry, 0x71, &[3 << 16 | 2, 4]);
        assert_eq!([0x620, 0x624, 0x628, 0x62C].map(|at| geometry.read(at)), [2, 3, 4, UNIT]);
        port(&mut geometry, 0x72, &[0x200]); // -1
        assert_eq!(geometry.read(0x630), 0xF000);
    }
}
