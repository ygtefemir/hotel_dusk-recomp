// The last step of a network in network.rs: puts the picture together, twice as
// large. The network has only drawn what a plain mix of the pixels lacks.

@group(0) @binding(0) var result : texture_storage_2d<rgba8unorm, write>;
@group(0) @binding(1) var picture : texture_2d<f32>;
@group(0) @binding(2) var blend : sampler;
// One layer for each of red, green and blue. The four numbers of a pixel belong
// to the four pixels that it becomes.
@group(0) @binding(3) var details : texture_2d_array<f32>;

@compute @workgroup_size(8, 8)
fn put_together(@builtin(global_invocation_id) id : vec3u) {
    let size = textureDimensions(result);
    if any(id.xy >= size) {
        return;
    }
    let part = id.y % 2 * 2 + id.x % 2;
    var color = textureSampleLevel(picture, blend, (vec2f(id.xy) + 0.5) / vec2f(size), 0).rgb;
    for (var n = 0; n < 3; n++) {
        color[n] += textureLoad(details, id.xy / 2, n, 0)[part];
    }
    textureStore(result, id.xy, vec4f(clamp(color, vec3f(0), vec3f(1)), 1));
}
