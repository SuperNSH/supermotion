fn sample_map_grad(
    image: texture_2d<f32>,
    image_sampler: sampler,
    slot: u32,
    uv: vec2f,
    duv_dx: vec2f,
    duv_dy: vec2f,
    repeat: vec2f,
    xform: vec4f,
) -> vec4f {
    let at = transform_uv(uv, repeat, xform);
    let size = vec2f(textureDimensions(image));
    let dx = transform_uv_grad(duv_dx, repeat, xform);
    let dy = transform_uv_grad(duv_dy, repeat, xform);
    let len_x = length(dx * size);
    let len_y = length(dy * size);
    let major = max(len_x, len_y);
    let minor = min(len_x, len_y);
    if textureNumLevels(image) == 1u || !(major > 1.0 && major < 1e18) {
        return textureSampleLevel(image, image_sampler, at, 0.0);
    }
    let allowed = f32(max((draw.extra_clip_info.w >> (slot * 5u)) & 31u, 1u));
    let taps = ceil(clamp(major / max(minor, 1.0), 1.0, allowed));
    let lod = log2(max(major / taps, minor));
    let along = select(dy, dx, len_x >= len_y);
    let inside = lod <= 0.0;
    let span = select(1.0, (1.0 - 1.0 / major) * taps / max(taps - 1.0, 1.0), inside);
    var sum = vec4f(0.0);
    for (var i = 0.0; i < taps; i += 1.0) {
        sum += textureSampleLevel(image, image_sampler, at + along * (((i + 0.5) / taps - 0.5) * span), max(lod, 0.0));
    }
    return sum / taps;
}
