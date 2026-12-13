// A scaled canvas tile. Collapse the two positive weights on each axis
// into a bilinear lookup and use four taps for the negative cubic lobes.
// Omit the small diagonal products and normalize to preserve flat colours.
// 3 = standalone premultiplied image, 4 = padded tile in the atlas.
fn zoom_sample(uv: vec2<f32>, mode: f32) -> vec4<f32> {
    if mode < 2.5 { return textureSampleLevel(atlas, tex_sampler, uv, 0.); }
    let dim = vec2<f32>(textureDimensions(atlas));
    let p = uv * dim - 0.5;
    let f = fract(p);
    let inv = vec2(1.) - f;
    let lo = -0.36 * inv * inv * f;
    let hi = -0.36 * f * f * inv;
    let mid = vec2(1.) - lo - hi;
    let base = floor(p) + 0.5;
    let m = base + (f + lo - 2. * hi) / mid;
    var left = base - 1.;
    var right = base + 2.;
    if mode > 3.5 {
        // The atlas duplicates just one texel per side. Never read the
        // next slot, even when an edge maps to half a source pixel.
        let slot = floor(uv * dim / 258.) * 258.;
        left = max(left, slot + 0.5);
        right = min(right, slot + 257.5);
    }
    let center = textureSampleLevel(atlas, tex_sampler, m / dim, 0.);
    let x0 = textureSampleLevel(atlas, tex_sampler, vec2(left.x, m.y) / dim, 0.);
    let x1 = textureSampleLevel(atlas, tex_sampler, vec2(right.x, m.y) / dim, 0.);
    let y0 = textureSampleLevel(atlas, tex_sampler, vec2(m.x, left.y) / dim, 0.);
    let y1 = textureSampleLevel(atlas, tex_sampler, vec2(m.x, right.y) / dim, 0.);
    let a = lo / mid;
    let b = hi / mid;
    let result = (center + x0*a.x + x1*b.x + y0*a.y + y1*b.y) /
                 (1. + a.x + a.y + b.x + b.y);
    // Limit ringing at thin high-contrast strokes and keep alpha premultiplied.
    let bounded = clamp(result, center - 0.045, center + 0.045);
    let alpha = clamp(bounded.a, 0., 1.);
    return vec4(clamp(bounded.rgb, vec3(0.), vec3(alpha)), alpha);
}
