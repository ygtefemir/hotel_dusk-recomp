// Shows a picture in the window, enlarged by any factor. Each of its pixels is
// a plain color or a mix of places in the large pictures (see `Origin` in
// origin.rs).

@group(0) @binding(0) var picture : texture_2d<u32>;
@group(0) @binding(1) var large : texture_2d_array<f32>;
@group(0) @binding(2) var blend : sampler;
// 1: the picture is enlarged with `between_pixels` of edges.wgsl
@group(0) @binding(3) var<uniform> soft : u32;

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

// The part that a large picture has in a color. `away` is the way from the
// middle of the pixel.
fn part(word : u32, away : vec2f) -> vec3f {
    let middle = vec2f(f32(word & 0xFF), f32(word >> 8 & 0xFF)) + 0.5;
    // The console is held like a book: its x goes up, its y to the right
    let at = (middle + vec2f(-away.y, away.x)) / vec2f(256, 192);
    let color = textureSampleLevel(large, blend, at, word >> 16 & 7, 0).rgb;
    return color * f32(word >> 19) / 4096;
}

// The color at a place, as if this pixel of the picture were there.
fn color_of(pixel : vec2i, at : vec2f) -> vec3f {
    let last = vec2i(textureDimensions(picture)) - 1;
    let shown = textureLoad(picture, clamp(pixel, vec2i(0), last), 0);
    if shown.z == 0 {
        return unpack(shown.x);
    }
    let away = at - vec2f(pixel) - 0.5;
    let rest = (vec3u(shown.y) >> vec3u(0, 10, 20)) & vec3u(0x3FF);
    var color = vec3f(rest) / (63 * 16) + part(shown.z, away);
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

fn smooth_color(at : vec2f) -> vec3f {
    let first = vec2i(floor(at - 0.5));
    var pixels : array<vec4f, 16>;
    for (var n = 0; n < 16; n++) {
        pixels[n] = vec4f(color_of(first - 1 + vec2i(n % 4, n / 4), at), 1);
    }
    return between_pixels(&pixels, fract(at - 0.5)).rgb;
}

// Every plain pixel of the picture stays a sharp square, unless `soft` is on.
// Only on the border of two of them, in the width of one pixel of the window,
// their colors are mixed: without that some squares would be wider than others
// when the factor is not a whole number.
@fragment
fn color(corner : Corner) -> @location(0) vec4f {
    let at = corner.at * vec2f(textureDimensions(picture));
    let border = round(at);
    let second = clamp((at - border) / fwidth(at) + 0.5, vec2f(0), vec2f(1));
    let pixel = vec2i(border);
    let large_only = is_large(pixel - 1) && is_large(pixel) && is_large(pixel - vec2i(1, 0)) && is_large(pixel - vec2i(0, 1));
    if soft == 1 && !large_only {
        return vec4f(smooth_color(at), 1);
    }
    var color = vec3f(0);
    for (var n = 0; n < 4; n++) {
        let side = vec2i(n & 1, n >> 1);
        let weights = select(1 - second, second, side == vec2i(1));
        let weight = weights.x * weights.y;
        if weight > 0 {
            color += color_of(pixel - 1 + side, at) * weight;
        }
    }
    return vec4f(color, 1);
}
