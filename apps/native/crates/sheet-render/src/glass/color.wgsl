// A bounded effect slot supplies the scissor and an exact copy of the pixels
// behind it. Keep the shape and clipping coverage identical to Rune's blur.
struct Params {
    rect: vec4<f32>,
    radii: vec4<f32>,
    clip: vec4<f32>,
    fade: vec4<u32>,
    origin_stops: vec4<f32>,
    // opacity, sRGB blending, slant, alpha multiplier
    flags: vec4<f32>,
    count: f32,
    frost: f32,
    taps: f32,
    final_pass: f32,
    bounds: vec4<f32>,
    offset: vec4<f32>,
    foreground: vec4<f32>,
    rows: array<vec4<f32>ROW_COUNT>,
}
@group(0) @binding(0) var<PARAM_SPACE> u: Params;
@group(0) @binding(1) var backdrop: texture_2d<f32>;
@group(0) @binding(2) var source: texture_2d<f32>;
@group(0) @binding(3) var foreground: texture_2d<f32>;

@vertex
fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    let v = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
    return vec4<f32>(v * 2.0 - vec2<f32>(1.0), 0.0, 1.0);
}

fn tap(p: vec2<f32>) -> vec4<f32> {
    return textureLoad(source, vec2<i32>(clamp(floor(p), u.bounds.xy, u.bounds.zw)), 0);
}

fn filtered(p: vec2<f32>) -> vec4<f32> {
    if (u.taps > 0.0) {
        var sum = tap(p) * u.rows[0].z;
        for (var i = 1u; i < u32(u.taps); i++) {
            let d = u.rows[i];
            sum += (tap(p + d.xy) + tap(p - d.xy)) * d.z;
        }
        return sum;
    }
    if (u.frost > 0.0) {
        var sum = vec4<f32>(0.0);
        for (var i = 0u; i < u32(u.frost); i++) {
            let d = u.rows[i];
            sum += tap(p + d.xy) + tap(p - d.xy) + tap(p + d.zw) + tap(p - d.zw);
        }
        return sum / (4.0 * u.frost);
    }
    // CSS color functions work on straight sRGB, even in a linear target.
    let src = tap(p);
    if (u.count == 0.0) { return src; }
    var c = clamp(src.rgb / max(src.a, 0.000001), vec3<f32>(0.0), vec3<f32>(1.0));
    if (u.flags.y == 0.0) {
        c = select(1.055 * pow(c, vec3<f32>(1.0 / 2.4)) - vec3<f32>(0.055), 12.92 * c, c <= vec3<f32>(0.0031308));
    }
    for (var i = 0u; i < u32(u.count); i++) {
        let v = vec4<f32>(c, 1.0);
        let at = i * 3u;
        c = clamp(vec3<f32>(dot(u.rows[at], v), dot(u.rows[at + 1u], v), dot(u.rows[at + 2u], v)),
            vec3<f32>(0.0), vec3<f32>(1.0));
    }
    if (u.flags.y == 0.0) {
        c = select(pow((c + vec3<f32>(0.055)) / 1.055, vec3<f32>(2.4)), c / 12.92, c <= vec3<f32>(0.04045));
    }
    let a = src.a * u.flags.w;
    return vec4<f32>(c * a, a);
}

@fragment
fn fs(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let p = pos.xy + u.offset.xy;
    if (u.final_pass == 0.0) { return filtered(p); }
    let screen = pos.xy + u.origin_stops.xy;
    let half = u.rect.zw * 0.5;
    let dist = sd_slanted(screen - (u.rect.xy + half), half, u.radii, u.flags.z);
    let clip = clip_alpha_stops(screen, u.clip, u.fade, u.origin_stops.zw);
    // A lens has already clipped its own surface. Its saved backdrop is
    // local to the bounded copy, while a filter chain reads the window.
    let lens = u.final_pass == 2.0;
    var coverage = select(clamp(0.5 - dist, 0.0, 1.0) * clip, 1.0, lens) * u.flags.x;
    let local = screen - u.foreground.xy;
    if (all(local >= vec2<f32>(0.0)) && all(local < u.foreground.zw)) {
        // Rune draws the foreground over us next with alpha a * opacity.
        // Leave exactly opacity * (1 - a) of the filtered backdrop after
        // that draw, as if both had been faded together.
        let a = textureLoad(foreground, vec2<i32>(floor(local)), 0).a;
        coverage *= (1.0 - a) / max(1.0 - a * u.flags.x, 0.000001);
    }
    // At zero coverage the lens still needs to restore the saved pixel.
    if (!lens && coverage <= 0.0) { discard; }
    let original_pos = select(screen, pos.xy - u.bounds.xy + floor(u.origin_stops.xy), lens);
    let original = textureLoad(backdrop, vec2<i32>(floor(original_pos)), 0);
    return mix(original, filtered(p), coverage);
}
