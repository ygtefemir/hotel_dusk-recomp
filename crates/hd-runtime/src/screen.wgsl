// Shows a picture in the window, enlarged by any factor. Each of its pixels is
// a plain color or a mix of places in the large pictures (see `Origin` in
// origin.rs).

@group(0) @binding(0) var picture : texture_2d<u32>;
@group(0) @binding(1) var large : texture_2d_array<f32>;
@group(0) @binding(2) var blend : sampler;
// 1: the pixels of the picture are mixed, too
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

// Every plain pixel of the picture stays a sharp square, unless `soft` is on.
// Only on the border of two of them, in the width of one pixel of the window,
// their colors are mixed: without that some squares would be wider than others
// when the factor is not a whole number. `soft` mixes them all the way from the
// middle of one to the middle of the next.
@fragment
fn color(corner : Corner) -> @location(0) vec4f {
    let at = corner.at * vec2f(textureDimensions(picture));
    let border = round(at);
    let width = select(fwidth(at), vec2f(1), soft == 1);
    let second = clamp((at - border) / width + 0.5, vec2f(0), vec2f(1));
    let pixel = vec2i(border);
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
