// Draws the polygons of a scene like raster.rs, which explains the rules; the
// names are the same. There the program goes through the rows of a polygon,
// here every pixel finds out by itself where its row begins and ends. That way
// both pictures can be compared.
//
// The large pictures are drawn as usual instead: the graphics card itself finds
// out which pixels are inside. See the end of this file.

struct Settings {
    width : f32,
    height : f32,
    depth_is_w : u32,
    textures : u32,
    // Only pixels with more alpha than this are drawn
    smallest_alpha : i32,
    // The pixels of textures are mixed in the large pictures: 1: the four
    // nearest, 2: with smooth lines
    soft : u32,
}

struct Polygon {
    first : u32,
    count : u32,
    // 1: a line between two corners, the upper one first
    is_line : u32,
    attributes : u32,
    texture : u32,
    palette : u32,
    // The rectangle around it, without the last column and row
    left : i32,
    top : i32,
    right : i32,
    bottom : i32,
}

struct Corner {
    // In 64ths of a pixel
    x : i32,
    y : i32,
    depth : i32,
    w : i32,
    // Red, green, blue and the place in the texture
    values : array<i32, 5>,
    // The same place in pixels, not rounded
    exact_x : f32,
    exact_y : f32,
}

@group(0) @binding(0) var<uniform> settings : Settings;
@group(0) @binding(1) var<storage, read> polygons : array<Polygon>;
@group(0) @binding(2) var<storage, read> corners : array<Corner>;
// Textures, then their palettes, as they lie in video memory
@group(0) @binding(3) var<storage, read> memory : array<u32>;

const PART_BITS = 6u;
const SOLID = 31;
const TEXTURE_MASK = 0x7FFFFu;
const PALETTE_START = 0x80000u;
const PALETTE_MASK = 0x1FFFFu;

struct Place {
    @builtin(position) place : vec4f,
    @location(0) @interpolate(flat) polygon : u32,
}

// The rectangle around a polygon
@vertex
fn corner(@builtin(vertex_index) n : u32, @builtin(instance_index) index : u32) -> Place {
    let polygon = polygons[index];
    let x = select(polygon.left, polygon.right, (n & 1) == 1);
    let y = select(polygon.top, polygon.bottom, (n >> 1) == 1);
    let at = vec2f(f32(x) / settings.width, f32(y) / settings.height);
    return Place(vec4f(at.x * 2 - 1, 1 - at.y * 2, 0, 1), index);
}

// a / b rounded down, for b > 0
fn divide(a : i32, b : i32) -> i32 {
    return a / b - select(0, 1, a % b < 0);
}

// Exactly a + (b - a) * at / length rounded down, without a large product.
fn even(a : i32, b : i32, at : i32, length : i32) -> i32 {
    let way = b - a;
    return a + way / length * at + divide(way % length * at, length);
}

// The part of the way that `at` of `length` steps are when a and b are at
// different distances. These numbers need more than 32 bits.
fn part(a : Corner, b : Corner, at : i32, length : i32) -> f32 {
    let first = f32(at) * f32(a.w);
    return first / (first + f32(length - at) * f32(b.w));
}

// Rounded down. What is a whole number may come out a little too small.
fn far(a : i32, b : i32, part : f32) -> i32 {
    return a + i32(floor(f32(b - a) * part + 1.0 / 256));
}

fn between(a : Corner, b : Corner, at : i32, length : i32) -> Corner {
    var point : Corner;
    point.x = even(a.x, b.x, at, length);
    point.y = a.y;
    if a.w == b.w {
        point.depth = even(a.depth, b.depth, at, length);
        point.w = a.w;
        for (var n = 0; n < 5; n++) {
            point.values[n] = even(a.values[n], b.values[n], at, length);
        }
        return point;
    }
    let part = part(a, b, at, length);
    if settings.depth_is_w == 1 {
        point.depth = far(a.depth, b.depth, part);
    } else {
        point.depth = even(a.depth, b.depth, at, length);
    }
    point.w = far(a.w, b.w, part);
    for (var n = 0; n < 5; n++) {
        point.values[n] = far(a.values[n], b.values[n], part);
    }
    return point;
}

struct Row {
    left : Corner,
    right : Corner,
}

fn line_row(polygon : Polygon, y : i32) -> Row {
    let a = corners[polygon.first];
    let b = corners[polygon.first + 1];
    let height = b.y - a.y;
    if height == 0 {
        return Row(a, b);
    }
    let start = between(a, b, y - a.y, height);
    let end = between(a, b, y + 1 - a.y, height);
    if end.x < start.x {
        return Row(end, start);
    }
    return Row(start, end);
}

// An edge from its upper to its lower corner
fn edge(polygon : Polygon, n : u32) -> Row {
    let a = corners[polygon.first + n];
    let b = corners[polygon.first + (n + 1) % polygon.count];
    if a.y < b.y {
        return Row(a, b);
    }
    return Row(b, a);
}

fn polygon_row(polygon : Polygon, y : i32) -> Row {
    var found = false;
    var left = 0u;
    var right = 0u;
    var left_x = 0;
    var right_x = 0;
    for (var n = 0u; n < polygon.count; n++) {
        let edge = edge(polygon, n);
        if y < edge.left.y || y >= edge.right.y {
            continue;
        }
        let x = even(edge.left.x, edge.right.x, y - edge.left.y, edge.right.y - edge.left.y);
        if !found || x < left_x {
            left = n;
            left_x = x;
        }
        if !found || (x >= right_x && left != n) {
            right = n;
            right_x = x;
        }
        found = true;
    }
    if !found {
        discard;
    }
    let first = edge(polygon, left);
    let last = edge(polygon, right);
    return Row(
        between(first.left, first.right, y - first.left.y, first.right.y - first.left.y),
        between(last.left, last.right, y - last.left.y, last.right.y - last.left.y),
    );
}

struct Dot {
    // From 0 to 63
    color : vec3i,
    alpha : i32,
    depth : i32,
}

fn draw(place : Place) -> Dot {
    let polygon = polygons[place.polygon];
    let x = i32(place.place.x);
    let y = i32(place.place.y);
    var row : Row;
    if polygon.is_line == 1 {
        row = line_row(polygon, y);
    } else {
        row = polygon_row(polygon, y);
    }
    let start = row.left.x >> PART_BITS;
    let end = max(row.right.x >> PART_BITS, start + i32(polygon.is_line));
    if x < start || x >= end {
        discard;
    }
    let inside = max((x << PART_BITS) - row.left.x, 0);
    let length = max(row.right.x - row.left.x, 1);
    let point = between(row.left, row.right, min(inside, length), length);
    let color = color(polygon, point);
    if color.a <= settings.smallest_alpha {
        discard;
    }
    return Dot(color.rgb, color.a, point.depth);
}

fn rgb(color : u32) -> vec3i {
    let c = vec3i((vec3u(color) >> vec3u(0, 5, 10)) & vec3u(0x1F));
    return c * 2 + (c + 31) / 32;
}

fn color(polygon : Polygon, point : Corner) -> vec4i {
    let vertex = vec3i(point.values[0], point.values[1], point.values[2]);
    var alpha = i32(polygon.attributes >> 16 & 0x1F);
    if alpha == 0 {
        alpha = SOLID; // the lines of a wire-frame
    }
    if settings.textures == 0 || (polygon.texture >> 26 & 7) == 0 {
        return vec4i(vertex, alpha);
    }
    let found = texel(polygon, point.values[3] >> 4, point.values[4] >> 4);
    let texel = rgb(found.color);
    if (polygon.attributes >> 4 & 3) == 1 {
        let mixed = (texel * found.alpha + vertex * (31 - found.alpha)) / 32;
        let exact = select(vertex, texel, found.alpha == SOLID);
        return vec4i(select(mixed, exact, found.alpha == 0 || found.alpha == SOLID), alpha);
    }
    return vec4i(((texel + 1) * (vertex + 1) - 1) / 64, ((found.alpha + 1) * (alpha + 1) - 1) / 32);
}

struct Texel {
    color : u32,
    alpha : i32,
}

fn byte(at : u32) -> u32 {
    let offset = at & TEXTURE_MASK;
    return memory[offset / 4] >> (offset % 4 * 8) & 0xFF;
}

fn half(at : u32) -> u32 {
    return memory[at / 4] >> (at % 4 * 8) & 0xFFFF;
}

fn palette(at : u32) -> u32 {
    return half(PALETTE_START + (at & PALETTE_MASK));
}

fn indexed(polygon : Polygon, index : u32, unit : u32) -> Texel {
    let hole = index == 0 && (polygon.texture >> 29 & 1) == 1;
    return Texel(palette(polygon.palette * unit + index * 2), select(SOLID, 0, hole));
}

fn inside_texture(texture : u32, at : i32, size : i32, repeat : u32) -> u32 {
    let inside = at & (size - 1);
    if (texture >> repeat & 1) == 0 {
        return u32(clamp(at, 0, size - 1));
    }
    if (texture >> (repeat + 2) & 1) == 1 && (at & size) != 0 {
        return u32(size - 1 - inside);
    }
    return u32(inside);
}

fn texel(polygon : Polygon, s_place : i32, t_place : i32) -> Texel {
    let texture = polygon.texture;
    let width = 8u << (texture >> 20 & 7);
    let height = 8u << (texture >> 23 & 7);
    let s = inside_texture(texture, s_place, i32(width), 16);
    let t = inside_texture(texture, t_place, i32(height), 17);
    let start = (texture & 0xFFFF) * 8;
    let at = t * width + s;
    switch texture >> 26 & 7 {
        case 1: {
            let value = byte(start + at);
            let alpha = value >> 5;
            return Texel(palette(polygon.palette * 16 + (value & 0x1F) * 2), i32(alpha * 4 + alpha / 2));
        }
        case 2: { return indexed(polygon, byte(start + at / 4) >> (at % 4 * 2) & 3, 8); }
        case 3: { return indexed(polygon, byte(start + at / 2) >> (at % 2 * 4) & 0xF, 16); }
        case 4: { return indexed(polygon, byte(start + at), 16); }
        case 5: { return compressed(polygon, start, width, s, t); }
        case 6: {
            let value = byte(start + at);
            return Texel(palette(polygon.palette * 16 + (value & 7) * 2), i32(value >> 3));
        }
        default: {
            let color = half((start + at * 2) & TEXTURE_MASK);
            return Texel(color, select(0, SOLID, color >> 15 == 1));
        }
    }
}

fn compressed(polygon : Polygon, start : u32, width : u32, s : u32, t : u32) -> Texel {
    let block = (start + (t / 4 * (width / 4) + s / 4) * 4) & TEXTURE_MASK;
    let index = byte(block + t % 4) >> (s % 4 * 2) & 3;
    let info = half(0x20000 + (block & 0x1FFFF) / 2 + select(0u, 0x10000u, block >= 0x40000));
    let colors = polygon.palette * 16 + (info & 0x3FFF) * 4;
    let mode = info >> 14;
    if index == 3 && mode < 2 {
        return Texel(0, 0);
    }
    if index < 2 || mode == 0 || mode == 2 {
        return Texel(palette(colors + index * 2), SOLID);
    }
    // Weighted mean of the first two colors
    var parts = vec2u(1, 1);
    if mode == 3 {
        parts = select(vec2u(3, 5), vec2u(5, 3), index == 2);
    }
    let shifts = vec3u(0, 5, 10);
    let first = (vec3u(palette(colors)) >> shifts) & vec3u(0x1F);
    let second = (vec3u(palette(colors + 2)) >> shifts) & vec3u(0x1F);
    let mean = ((first * parts.x + second * parts.y) / (parts.x + parts.y)) << shifts;
    return Texel(mean.x | mean.y | mean.z, SOLID);
}

struct Result {
    // Colors from 0 to 63; alpha as the part that is mixed in, 32nds
    @location(0) color : vec4f,
    @builtin(frag_depth) depth : f32,
}

fn result(dot : Dot) -> Result {
    let part = f32(dot.alpha + 1) / 32;
    return Result(vec4f(vec3f(dot.color) * part, part), f32(dot.depth) / f32(0xFFFFFF));
}

// A polygon can have solid and translucent pixels. They follow different
// rules, so each kind is drawn by itself.
@fragment
fn solid(place : Place) -> Result {
    let dot = draw(place);
    if dot.alpha < SOLID {
        discard;
    }
    return result(dot);
}

@fragment
fn translucent(place : Place) -> Result {
    let dot = draw(place);
    if dot.alpha == SOLID {
        discard;
    }
    return result(dot);
}

// Large pictures

struct Point {
    @builtin(position) place : vec4f,
    @location(0) @interpolate(flat) polygon : u32,
    // Only from places inside of the polygon, also on its edges
    @location(1) @interpolate(perspective, centroid) color : vec3f,
    @location(2) @interpolate(perspective, centroid) texture : vec2f,
    // The first and last pixel of the texture that the polygon shows. What is
    // next to them belongs to another picture.
    @location(3) @interpolate(flat) used : vec4i,
}

// Half of the width of a line, in pixels of the DS
const HALF_LINE = 0.25;

// The corners of a polygon from both sides in turn: 0, last, 1, last but one
// and so on. That makes a strip of triangles which covers all of it.
@vertex
fn large_corner(@builtin(vertex_index) n : u32, @builtin(instance_index) index : u32) -> Point {
    let polygon = polygons[index];
    let i = min(n, polygon.count - 1);
    var number = select(i / 2, polygon.count - (i + 1) / 2, (i & 1) == 1);
    var shift = vec2f(0);
    if polygon.is_line == 1 {
        // A narrow rectangle around the line
        let a = corners[polygon.first];
        let b = corners[polygon.first + 1];
        let way = vec2f(b.exact_x - a.exact_x, b.exact_y - a.exact_y);
        let along = select(vec2f(1, 0), way / max(length(way), 0.001), length(way) > 0.001) * HALF_LINE;
        let side = vec2f(-along.y, along.x);
        let k = min(n, 3u);
        number = k / 2;
        shift = select(-along, along, number == 1) + select(-side, side, (k & 1) == 1);
    }
    let corner = corners[polygon.first + number];
    let at = (vec2f(corner.exact_x, corner.exact_y) + shift) / vec2f(settings.width, settings.height);
    // The graphics card divides by w again and uses it for the distance
    let w = f32(corner.w);
    let place = vec3f(at.x * 2 - 1, 1 - at.y * 2, f32(corner.depth) / f32(0xFFFFFF));
    let values = corner.values;
    var least = vec2i(corner.values[3], corner.values[4]);
    var most = least;
    for (var k = 0u; k < polygon.count; k++) {
        let other = corners[polygon.first + k].values;
        least = min(least, vec2i(other[3], other[4]));
        most = max(most, vec2i(other[3], other[4]));
    }
    let start = least >> vec2u(4);
    let end = max((most + 15) >> vec2u(4), start + 1);
    return Point(
        vec4f(place * w, w),
        index,
        vec3f(f32(values[0]), f32(values[1]), f32(values[2])),
        vec2f(f32(values[3]), f32(values[4])),
        vec4i(start, end - 1),
    );
}

// A pixel of the texture. All parts are from 0 to 1, and the color has less
// weight the more transparent it is.
fn soft_texel(polygon : Polygon, at : vec2i, used : vec4i) -> vec4f {
    let place = clamp(at, used.xy, used.zw);
    let found = texel(polygon, place.x, place.y);
    return vec4f(vec3f(rgb(found.color)) / 63, 1) * f32(found.alpha) / 31;
}

// The mix of the pixels of a texture around a place. `step` is how far it is
// to the place of the next pixel of the window, in pixels of the texture.
fn soft_mix(polygon : Polygon, point : Point, step : f32) -> vec4f {
    let at = point.texture / 16 - 0.5;
    let part = fract(at);
    let n = vec2i(floor(at));
    let a = soft_texel(polygon, n, point.used);
    let b = soft_texel(polygon, n + vec2i(1, 0), point.used);
    let c = soft_texel(polygon, n + vec2i(0, 1), point.used);
    let d = soft_texel(polygon, n + 1, point.used);
    // Enlarged
    if settings.soft == 2 && step < 1 && has_line(a, b, c, d) {
        var pixels : array<vec4f, 16>;
        for (var k = 0; k < 16; k++) {
            pixels[k] = soft_texel(polygon, n - 1 + vec2i(k % 4, k / 4), point.used);
        }
        return between_pixels(&pixels, part, 1);
    }
    return plain_mix(a, b, c, d, part);
}

// Like `color`, but with a mix of the pixels of the texture.
fn soft_color(polygon : Polygon, point : Point, step : f32) -> vec4f {
    let mixed = soft_mix(polygon, point, step);
    let texel = mixed.rgb / max(mixed.a, 0.001);

    let vertex = point.color / 63;
    let alpha = polygon.attributes >> 16 & 0x1F;
    let format = polygon.texture >> 26 & 7;
    var part_shown = mixed.a;
    if (alpha == 0 || alpha == 31) && format != 1 && format != 6 {
        // Drawn with the solid polygons, so there is nothing in between
        part_shown = select(0.0, 1.0, part_shown >= 0.5);
    }
    let whole = select(f32(alpha), f32(SOLID), alpha == 0);
    if (polygon.attributes >> 4 & 3) == 1 {
        return vec4f(mix(vertex, texel, part_shown), whole);
    }
    return vec4f(texel * vertex, part_shown * whole);
}

// Red, green and blue from 0 to 1, alpha from 0 to 31
fn large_color(point : Point) -> vec4f {
    let steps = fwidth(point.texture) / 16;
    let polygon = polygons[point.polygon];
    if settings.soft != 0 && settings.textures == 1 && (polygon.texture >> 26 & 7) != 0 {
        let color = soft_color(polygon, point, max(steps.x, steps.y));
        if color.a < f32(settings.smallest_alpha) + 0.5 {
            discard;
        }
        return color;
    }
    // What is a whole number may come out a little too small
    let vertex = vec3i(floor(point.color + 1.0 / 256));
    let texture = vec2i(floor(point.texture + 1.0 / 256));
    var corner : Corner;
    corner.values = array(vertex.r, vertex.g, vertex.b, texture.x, texture.y);
    let color = color(polygon, corner);
    if color.a <= settings.smallest_alpha {
        discard;
    }
    return vec4f(vec3f(color.rgb) / 63, f32(color.a));
}

fn is_solid(color : vec4f) -> bool {
    return color.a > f32(SOLID) - 0.5;
}

fn large_result(color : vec4f) -> vec4f {
    let part = (color.a + 1) / 32;
    return vec4f(color.rgb * part, part);
}

@fragment
fn large_solid(point : Point) -> @location(0) vec4f {
    let color = large_color(point);
    if !is_solid(color) {
        discard;
    }
    return large_result(color);
}

@fragment
fn large_translucent(point : Point) -> @location(0) vec4f {
    let color = large_color(point);
    if is_solid(color) {
        discard;
    }
    return large_result(color);
}
