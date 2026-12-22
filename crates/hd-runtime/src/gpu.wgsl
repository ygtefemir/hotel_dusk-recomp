// Draws the polygons of a scene like raster.rs, which explains the rules; the
// names are the same. There the program goes through the rows of a polygon,
// here every pixel finds out by itself where its row begins and ends. That way
// both pictures can be compared.

struct Settings {
    width : f32,
    height : f32,
    depth_is_w : u32,
    textures : u32,
    // Only pixels with more alpha than this are drawn
    smallest_alpha : i32,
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
