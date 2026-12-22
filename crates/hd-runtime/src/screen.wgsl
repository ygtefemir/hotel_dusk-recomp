// Shows a picture in the window, enlarged by any factor.

@group(0) @binding(0) var picture : texture_2d<f32>;
@group(0) @binding(1) var blend : sampler;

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

// Every pixel of the picture stays a sharp square. Only on the border of two
// of them, in the width of one pixel of the window, their colors are mixed:
// without that some squares would be wider than others when the factor is not
// a whole number.
@fragment
fn color(corner : Corner) -> @location(0) vec4f {
    let size = vec2f(textureDimensions(picture));
    let at = corner.at * size;
    let border = round(at);
    let near = clamp((at - border) / fwidth(at), vec2f(-0.5), vec2f(0.5));
    return vec4f(textureSampleLevel(picture, blend, (border + near) / size, 0).rgb, 1);
}
