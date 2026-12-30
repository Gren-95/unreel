// Draws a decoded picture, and the subtitles over it. The colour steps are those of color.rs, where they are tested.

struct Uniforms {
    // Left, top, right, bottom in clip space.
    place: vec4<f32>,
    // Where a place on the upright picture is in the stored one.
    across: vec4<f32>,
    down: vec4<f32>,
    matrix_red: vec4<f32>,
    matrix_green: vec4<f32>,
    matrix_blue: vec4<f32>,
    gamut_red: vec4<f32>,
    gamut_green: vec4<f32>,
    gamut_blue: vec4<f32>,
    // The largest number a texture holds, the peak, the screen's part of it.
    levels: vec4<f32>,
    // Which steps to take, and whether the target wants light instead of sRGB.
    modes: vec4<u32>,
}

@group(0) @binding(0) var<uniform> u: Uniforms;
@group(0) @binding(1) var first: texture_2d<u32>;
@group(0) @binding(2) var second: texture_2d<u32>;
@group(0) @binding(3) var overlay: texture_2d<f32>;

struct Corner {
    @builtin(position) position: vec4<f32>,
    @location(0) at: vec2<f32>,
}

@vertex
fn corner(@builtin(vertex_index) index: u32) -> Corner {
    // Two triangles: 0 1 2, 2 1 3.
    let which = array<u32, 6>(0u, 1u, 2u, 2u, 1u, 3u)[index];
    let at = vec2<f32>(f32(which & 1u), f32(which >> 1u));
    var out: Corner;
    out.at = at;
    out.position = vec4<f32>(mix(u.place.x, u.place.z, at.x), mix(u.place.y, u.place.w, at.y), 0.0, 1.0);
    return out;
}

// A place between dots, blended from the four around it. The textures hold whole numbers, which the graphics chip does
// not blend itself.
fn blended(plane: texture_2d<u32>, place: vec2<f32>) -> vec2<f32> {
    let size = vec2<i32>(textureDimensions(plane));
    let corner = floor(place - 0.5);
    let part = place - 0.5 - corner;
    let low = clamp(vec2<i32>(corner), vec2<i32>(0), size - 1);
    let high = clamp(vec2<i32>(corner) + 1, vec2<i32>(0), size - 1);
    let top = mix(vec2<f32>(textureLoad(plane, low, 0).xy), vec2<f32>(textureLoad(plane, vec2(high.x, low.y), 0).xy), part.x);
    let bottom = mix(vec2<f32>(textureLoad(plane, vec2(low.x, high.y), 0).xy), vec2<f32>(textureLoad(plane, high, 0).xy), part.x);
    return mix(top, bottom, part.y) / u.levels.x;
}

const WHITE_NITS = 203.0;
const M1 = 0.15930176;
const M2 = 78.84375;
const C1 = 0.8359375;
const C2 = 18.851563;
const C3 = 18.6875;

fn pq_from_nits(nits: f32) -> f32 {
    let light = pow(max(nits / 10000.0, 0.0), M1);
    return pow((C1 + C2 * light) / (1.0 + C3 * light), M2);
}

fn nits_from_pq(value: vec3<f32>) -> vec3<f32> {
    let root = pow(max(value, vec3(0.0)), vec3(1.0 / M2));
    return 10000.0 * pow(max(root - C1, vec3(0.0)) / (C2 - C3 * root), vec3(1.0 / M1));
}

fn scene_from_hlg(value: vec3<f32>) -> vec3<f32> {
    let high = (exp((value - 0.5599107) / 0.17883277) + 0.28466892) / 12.0;
    return select(high, value * value / 3.0, value <= vec3(0.5));
}

fn fit_to_screen(nits: f32) -> f32 {
    let peak = u.levels.y;
    let screen = u.levels.z;
    let value = min(pq_from_nits(nits) / peak, 1.0);
    let knee = 1.5 * screen - 0.5;
    var bent = value;
    if value >= knee && screen < 1.0 {
        let t = (value - knee) / (1.0 - knee);
        let t2 = t * t;
        let t3 = t2 * t;
        bent = (2.0 * t3 - 3.0 * t2 + 1.0) * knee + (t3 - 2.0 * t2 + t) * (1.0 - knee) + (3.0 * t2 - 2.0 * t3) * screen;
    }
    return nits_from_pq(vec3(bent * peak)).x;
}

fn to_screen_gamut(color: vec3<f32>) -> vec3<f32> {
    let c = vec4<f32>(color, 0.0);
    return clamp(vec3(dot(u.gamut_red, c), dot(u.gamut_green, c), dot(u.gamut_blue, c)), vec3(0.0), vec3(1.0));
}

fn srgb_from_light(light: vec3<f32>) -> vec3<f32> {
    return select(1.055 * pow(light, vec3(1.0 / 2.4)) - 0.055, light * 12.92, light <= vec3(0.0031308));
}

fn light_from_srgb(value: vec3<f32>) -> vec3<f32> {
    return select(pow((value + 0.055) / 1.055, vec3(2.4)), value / 12.92, value <= vec3(0.04045));
}

fn screen_color(yuv: vec3<f32>) -> vec3<f32> {
    let c = vec4<f32>(yuv, 1.0);
    let color = clamp(vec3(dot(u.matrix_red, c), dot(u.matrix_green, c), dot(u.matrix_blue, c)), vec3(0.0), vec3(1.0));
    var nits = vec3(0.0);
    switch u.modes.x {
        case 1u: {
            nits = nits_from_pq(color);
        }
        case 2u: {
            let scene = scene_from_hlg(color);
            nits = 1000.0 * pow(max(dot(scene, vec3(0.2627, 0.678, 0.0593)), 0.0), 0.2) * scene;
        }
        case 3u: {
            return pow(to_screen_gamut(pow(color, vec3(2.4))), vec3(1.0 / 2.4));
        }
        default: {
            return color;
        }
    }
    let brightest = max(nits.x, max(nits.y, nits.z));
    if brightest <= 0.0 {
        return vec3(0.0);
    }
    return srgb_from_light(to_screen_gamut(nits * (fit_to_screen(brightest) / brightest / WHITE_NITS)));
}

fn for_target(color: vec3<f32>) -> vec3<f32> {
    if u.modes.y == 1u {
        return light_from_srgb(color);
    }
    return color;
}

@fragment
fn picture(in: Corner) -> @location(0) vec4<f32> {
    let at = vec3<f32>(in.at, 1.0);
    let place = vec2(dot(u.across.xyz, at), dot(u.down.xyz, at));
    let luma = blended(first, place * vec2<f32>(textureDimensions(first))).x;
    // The colour dots sit a quarter dot to the left of the middle of the two they are for.
    let chroma = blended(second, place * vec2<f32>(textureDimensions(second)) + vec2(0.25, 0.0));
    return vec4<f32>(for_target(screen_color(vec3(luma, chroma))), 1.0);
}

@fragment
fn subtitles(in: Corner) -> @location(0) vec4<f32> {
    let size = vec2<f32>(textureDimensions(overlay));
    let dot = textureLoad(overlay, min(vec2<i32>(in.at * size), vec2<i32>(size) - 1), 0);
    if dot.a == 0.0 {
        discard;
    }
    return vec4<f32>(for_target(clamp(dot.rgb / dot.a, vec3(0.0), vec3(1.0))) * dot.a, dot.a);
}
