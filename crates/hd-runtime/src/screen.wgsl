// Shows a picture in the window, enlarged by any factor. Each of its pixels is
// a plain color or a mix of places in the large pictures (see `Origin` in
// origin.rs).

@group(0) @binding(0) var picture : texture_2d<u32>;
@group(0) @binding(1) var large : texture_2d_array<f32>;
@group(0) @binding(2) var blend : sampler;
// 0: every pixel stays a square, 1: the four nearest are mixed, 2: the picture
// is enlarged with `between_pixels` of edges.wgsl, 3: with a network of network.rs
@group(0) @binding(3) var<uniform> settings : Settings;
// The picture as `enlarge` or the network left it
@group(0) @binding(4) var enlarged : texture_2d<f32>;
// For each pixel: which place of which letter is over it (`letter` and
// `ink` of `Origin`)
@group(0) @binding(5) var inks : texture_2d<u32>;
// How far each place of a letter is from its edge: 1 is a pixel inside, 0 a
// pixel outside
@group(0) @binding(6) var shapes : texture_2d<f32>;

// As in screen.rs and letters.rs
const IN_ROW = 32;
const SIZE = 16.0;

// For `between_pixels`: letters and drawings have hard edges
const CONTRAST = 1.3;

struct Settings {
    soft : u32,
    // Whether letters are smooth lines, or squares like on the console
    has_smooth_text : u32,
}

struct Corner {
    @builtin(position) place : vec4f,
    // From 0 to 1, from the top left corner of the picture
    @location(0) at : vec2f,
}

@vertex
fn corner(@builtin(vertex_index) n : u32) -> Corner {
    let side = vec2f(f32(n & 1), f32(n >> 1));
    return Corner(vec4f(side.x * 2 - 1, 1 - side.y * 2, 0, 1), side);
}

fn unpack(color : u32) -> vec3f {
    return vec3f((vec3u(color) >> vec3u(16, 8, 0)) & vec3u(0xFF)) / 255;
}

// The console is held like a book: its x goes up, its y to the right
fn turned(way : vec2f) -> vec2f {
    return vec2f(-way.y, way.x);
}

// The part that a large picture has in a color. `away` is the way from the
// middle of the pixel.
fn part(word : u32, away : vec2f) -> vec3f {
    let middle = vec2f(f32(word & 0xFF), f32(word >> 8 & 0xFF)) + 0.5;
    let at = (middle + turned(away)) / vec2f(256, 192);
    let color = textureSampleLevel(large, blend, at, word >> 16 & 7, 0).rgb;
    return color * f32(word >> 19) / 4096;
}

// 16ths of a color, with 10 bits for each
fn unpack_parts(color : u32) -> vec3f {
    return vec3f((vec3u(color) >> vec3u(0, 10, 20)) & vec3u(0x3FF)) / (63 * 16);
}

// The color at a place, as if this pixel of the picture were there.
fn color_of(pixel : vec2i, at : vec2f) -> vec3f {
    let last = vec2i(textureDimensions(picture)) - 1;
    let shown = textureLoad(picture, clamp(pixel, vec2i(0), last), 0);
    if shown.z == 0 {
        return unpack(shown.x);
    }
    let away = at - vec2f(pixel) - 0.5;
    var color = unpack_parts(shown.y) + part(shown.z, away);
    if shown.w != 0 {
        color += part(shown.w, away);
    }
    return color;
}

// Whether the color comes from a large picture, which has all details already
fn is_large(pixel : vec2i) -> bool {
    let last = vec2i(textureDimensions(picture)) - 1;
    return textureLoad(picture, clamp(pixel, vec2i(0), last), 0).z != 0;
}

// The same for the four pixels around a place, the first of which is `first`
fn all_large(first : vec2i) -> bool {
    return is_large(first) && is_large(first + vec2i(1, 0)) && is_large(first + vec2i(0, 1)) && is_large(first + 1);
}

// Draws the enlarged picture, which may be smaller than the window: this is
// too much work for each pixel of a large monitor.
@fragment
fn enlarge(corner : Corner) -> @location(0) vec4f {
    let at = corner.at * vec2f(textureDimensions(picture));
    let first = vec2i(floor(at - 0.5));
    if all_large(first) {
        // `show` only needs this next to the plain pixels
        return vec4f(color_of(vec2i(floor(at)), at), 1);
    }
    let part = fract(at - 0.5);
    let a = vec4f(color_of(first, at), 1);
    let b = vec4f(color_of(first + vec2i(1, 0), at), 1);
    let c = vec4f(color_of(first + vec2i(0, 1), at), 1);
    let d = vec4f(color_of(first + 1, at), 1);
    if !has_line(a, b, c, d) {
        return plain_mix(a, b, c, d, part);
    }
    var pixels : array<vec4f, 16>;
    for (var n = 0; n < 16; n++) {
        pixels[n] = vec4f(color_of(first - 1 + vec2i(n % 4, n / 4), at), 1);
    }
    return between_pixels(&pixels, part, CONTRAST);
}

// A place near the corner `border` of four pixels: how much of its color comes
// from the right two, and how much from the lower two. They mix in a strip that
// is `width` wide, half of it on each side of the border.
fn second_share(at : vec2f, border : vec2f, width : vec2f) -> vec2f {
    return clamp((at - border) / width + 0.5, vec2f(0), vec2f(1));
}

// Draws the pixels that letters have on the console over the color.
fn with_square_letter(color : vec3f, at : vec2f, size : vec2f) -> vec4f {
    let border = round(at);
    let second = second_share(at, border, size);
    let last = vec2i(textureDimensions(inks)) - 1;
    var result = color;
    for (var n = 0; n < 4; n++) {
        let side = vec2i(n & 1, n >> 1);
        let weights = select(1 - second, second, side == vec2i(1));
        let ink = textureLoad(inks, clamp(vec2i(border) - 1 + side, vec2i(0), last), 0);
        if ink.x >> 31 == 1 {
            result += (unpack_parts(ink.y) - color) * weights.x * weights.y;
        }
    }
    return vec4f(result, 1);
}

// Draws the letter at a place over the color, if there is one. A pixel of the
// window is `size` pixels of the picture wide and high.
fn with_letter(color : vec3f, at : vec2f, size : vec2f) -> vec4f {
    if settings.has_smooth_text == 0 {
        return with_square_letter(color, at, size);
    }
    let pixel = vec2i(floor(at));
    let ink = textureLoad(inks, pixel, 0);
    if ink.x == 0 {
        return vec4f(color, 1);
    }
    let slot = (ink.x >> 8 & 0xFFFF) - 1;
    let middle = vec2f(f32(ink.x & 0xF), f32(ink.x >> 4 & 0xF)) + 0.5;
    let place = middle + turned(at - vec2f(pixel) - 0.5);
    let corner = vec2f(f32(slot % IN_ROW), f32(slot / IN_ROW)) * SIZE;
    let all = vec2f(textureDimensions(shapes)) / f32(textureDimensions(shapes).x) * SIZE * IN_ROW;
    let inside = textureSampleLevel(shapes, blend, (corner + place) / all, 0).r * 2 - 1;
    return vec4f(mix(color, unpack_parts(ink.y), clamp(inside / size.x + 0.5, 0, 1)), 1);
}

// The color of `enlarged` at a place from 0 to 1. A curve through four pixels in
// each direction (Catmull-Rom) keeps lines sharper than a mix of two. The two in
// the middle are read at once, from a place between them.
fn curve(at : vec2f) -> vec3f {
    let size = vec2f(textureDimensions(enlarged));
    let place = at * size - 0.5;
    let f = fract(place);
    let second = 1 + f * f * (1.5 * f - 2.5);
    let third = f * (0.5 + f * (2 - 1.5 * f));
    let weights = array(f * (f * (1 - 0.5 * f) - 0.5), second + third, f * f * (0.5 * f - 0.5));
    let middle = floor(place) + 0.5;
    let places = array(middle - 1, middle + third / (second + third), middle + 2);
    var color = vec3f(0);
    for (var n = 0; n < 9; n++) {
        let source = vec2f(places[n % 3].x, places[n / 3].y) / size;
        color += textureSampleLevel(enlarged, blend, source, 0).rgb * weights[n % 3].x * weights[n / 3].y;
    }
    return clamp(color, vec3f(0), vec3f(1));
}

// Every plain pixel of the picture stays a sharp square, unless `soft` is on.
// Only on the border of two of them, in the width of one pixel of the window,
// their colors are mixed: without that some squares would be wider than others
// when the factor is not a whole number.
@fragment
fn show(corner : Corner) -> @location(0) vec4f {
    let at = corner.at * vec2f(textureDimensions(picture));
    let border = round(at);
    let pixel = vec2i(border);
    let window_pixel = fwidth(at);
    let mixed = settings.soft != 0 && !all_large(pixel - 1);
    if mixed && settings.soft == 2 {
        return with_letter(textureSampleLevel(enlarged, blend, corner.at, 0).rgb, at, window_pixel);
    }
    let width = select(window_pixel, vec2f(1), mixed);
    let second = second_share(at, border, width);
    let has_drawing = mixed && settings.soft == 3;
    var drawing = vec3f(0);
    if has_drawing {
        drawing = curve(corner.at);
    }
    var color = vec3f(0);
    for (var n = 0; n < 4; n++) {
        let side = vec2i(n & 1, n >> 1);
        let weights = select(1 - second, second, side == vec2i(1));
        let weight = weights.x * weights.y;
        if weight > 0 {
            let near = pixel - 1 + side;
            if has_drawing && !is_large(near) {
                color += drawing * weight;
            } else {
                color += color_of(near, at) * weight;
            }
        }
    }
    return with_letter(color, at, window_pixel);
}
