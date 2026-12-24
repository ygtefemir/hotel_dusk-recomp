// Enlarges small pictures. Both other shaders begin with this file.
//
// A mix of the four nearest pixels is blurred, and a slanted line still has
// steps. Here the direction of the lines is found first. Along a line pixels
// from further away take part in the mix, across it only near ones. Where there
// is no line, the four nearest pixels are mixed: sand or old paper would get
// lines that are not there.

// How much longer the mix is along a line, and how much shorter across it
const ALONG = 0.5;
const ACROSS = 1.25;
// Below the first number there is no line, from the second one on there is: how
// much the changes agree about a direction, and how large they are
const CLEAR = vec2f(0.3, 0.8);
const LARGE = vec2f(0.06, 0.2);

// Pixels that differ by less look like one area. The colors of the DS have
// steps of 1/31.
const SAME = 0.04;

// Whether there can be a line between the four pixels around a place. If not,
// the shaders spare themselves the other twelve, which are most of the work.
fn has_line(a : vec4f, b : vec4f, c : vec4f, d : vec4f) -> bool {
    let range = max(max(a, b), max(c, d)) - min(min(a, b), min(c, d));
    return any(range > vec4f(SAME));
}

// The mix of the same four pixels, which are in rows.
fn plain_mix(a : vec4f, b : vec4f, c : vec4f, d : vec4f, part : vec2f) -> vec4f {
    return mix(mix(a, b, part.x), mix(c, d, part.x), part.y);
}

// The weight of a pixel by the square of its distance: like the kernel of
// Lanczos for two pixels, but without a sine.
fn lanczos(square : f32) -> f32 {
    let r = min(square, 4.0);
    let wave = 0.4 * r - 1;
    let window = 0.25 * r - 1;
    return (1.5625 * wave * wave - 0.5625) * window * window;
}

// How much something counts at a distance of up to 1.5 pixels
fn near(way : f32) -> f32 {
    let d = abs(way);
    return select(0.5 * (1.5 - d) * (1.5 - d), 0.75 - d * d, d < 0.5);
}

// How bright a pixel is. Its border to a hole counts as a line, too.
fn brightness(color : vec4f) -> f32 {
    return dot(color, vec4f(0.299, 0.587, 0.114, 1));
}

// A color further away from the middle between two others.
fn steep(color : vec4f, least : vec4f, most : vec4f, contrast : f32) -> vec4f {
    let middle = (least + most) / 2;
    return clamp(middle + (color - middle) * contrast, least, most);
}

// The color between the four middle ones of 4x4 pixels, which are in rows.
// `part` is the way from the first of the middle ones to the next. `contrast` is
// how much steeper the change from one side of an edge to the other is than in a
// mix: with 1 letters look soft, with more than 2 round lines get corners.
fn between_pixels(pixels : ptr<function, array<vec4f, 16>>, part : vec2f, contrast : f32) -> vec4f {
    var bright : array<f32, 16>;
    for (var n = 0; n < 16; n++) {
        bright[n] = brightness((*pixels)[n]);
    }
    // How the brightness changes in each square of four pixels. Squares of the
    // changes, because on both sides of a thin line they are opposite.
    var changes = vec3f(0);
    for (var n = 0; n < 9; n++) {
        let at = vec2i(n % 3, n / 3);
        let first = at.y * 4 + at.x;
        let falling = bright[first + 5] - bright[first];
        let rising = bright[first + 1] - bright[first + 4];
        let change = vec2f(falling + rising, falling - rising) / 2;
        let way = vec2f(at) - 0.5 - part;
        changes += vec3f(change * change, change.x * change.y) * near(way.x) * near(way.y);
    }
    // The direction in which it changes most, and how clear that is
    let twice = vec2f(changes.x - changes.y, 2 * changes.z);
    let strength = length(twice);
    let clear = strength / (changes.x + changes.y + 0.0001);
    let change = smoothstep(LARGE.x, LARGE.y, sqrt(changes.x + changes.y));
    let line = smoothstep(CLEAR.x, CLEAR.y, clear) * change;
    let middle = array((*pixels)[5], (*pixels)[6], (*pixels)[9], (*pixels)[10]);
    // No color that none of the nearest pixels has
    let least = min(min(middle[0], middle[1]), min(middle[2], middle[3]));
    let most = max(max(middle[0], middle[1]), max(middle[2], middle[3]));
    let steeper = mix(1.0, contrast, change);
    let plain = plain_mix(middle[0], middle[1], middle[2], middle[3], part);
    if line == 0 {
        return steep(plain, least, most, steeper);
    }
    let cosine = select(1.0, twice.x / strength, strength > 0.000001);
    let across = vec2f(sqrt(max(0.5 + 0.5 * cosine, 0)), sqrt(max(0.5 - 0.5 * cosine, 0)) * select(1.0, -1.0, twice.y < 0));
    let stretch = mix(vec2f(1), vec2f(ACROSS, ALONG), clear);

    var sum = vec4f(0);
    var weights = 0.0;
    for (var n = 0; n < 16; n++) {
        let way = vec2f(vec2i(n % 4, n / 4)) - 1 - part;
        let turned = vec2f(dot(way, across), dot(way, vec2f(-across.y, across.x))) * stretch;
        let weight = lanczos(dot(turned, turned));
        sum += (*pixels)[n] * weight;
        weights += weight;
    }
    return steep(mix(plain, clamp(sum / weights, least, most), line), least, most, steeper);
}
