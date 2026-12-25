// The model lies in a ball of radius 1 around the origin, Z up, its front towards -Y.
// Depth runs along the view from 0.01 (nearest to the camera) to 0.99.

const PI = 3.14159265;
const TAU = 6.2831853;
// The surroundings of the flat pictures.
const GREY = 0.2;

struct View {
    clip: mat4x4f,
    // The two lamps that cast shadows: their right and up, from which the shadow maps are made.
    key_right: vec4f,
    key_up: vec4f,
    rim_right: vec4f,
    rim_up: vec4f,
    // Towards the camera; the last number is how much of the ground shadow is seen.
    away: vec4f,
    // Cosine and sine of the yaw, pixels of the scene for one of the picture, height of the ground.
    turn: vec4f,
    // Width and height of the picture, its pixels for a length of 1, width of the ground.
    size: vec4f,
    // While a model turns into another: where the middle of its own ball lies, and the radius.
    place: vec4f,
    // How far it is on the way to the shape of the other: all of it, and the pieces that only it has. Then which of the
    // samples it covers, from and to.
    change: vec4f,
}

struct Material {
    base: vec4f,
    emissive: vec4f,
    specular: vec4f,
    metal: f32,
    rough: f32,
    occlusion: f32,
    cutoff: f32,
    clearcoat: f32,
    clearcoat_rough: f32,
    transmission: f32,
    mode: u32,
    unlit: u32,
    second: u32,
    maps: array<array<vec4f, 2>, 5>,
}

@group(0) @binding(0) var<uniform> view: View;

@group(1) @binding(0) var<uniform> material: Material;
@group(1) @binding(1) var base_map: texture_2d<f32>;
@group(1) @binding(2) var normal_map: texture_2d<f32>;
@group(1) @binding(3) var rough_map: texture_2d<f32>;
@group(1) @binding(4) var occlusion_map: texture_2d<f32>;
@group(1) @binding(5) var emissive_map: texture_2d<f32>;
@group(1) @binding(6) var base_sampler: sampler;
@group(1) @binding(7) var normal_sampler: sampler;
@group(1) @binding(8) var rough_sampler: sampler;
@group(1) @binding(9) var occlusion_sampler: sampler;
@group(1) @binding(10) var emissive_sampler: sampler;

@group(2) @binding(0) var gloss: texture_cube<f32>;
@group(2) @binding(1) var soft: texture_cube<f32>;
@group(2) @binding(2) var reflection: texture_2d<f32>;
@group(2) @binding(3) var smooth_sampler: sampler;
@group(2) @binding(4) var shadows: texture_depth_2d_array;
@group(2) @binding(5) var shadow_sampler: sampler_comparison;
@group(2) @binding(6) var crevices: texture_2d<f32>;

// ---------------------------------------------------------------------------------------------- the studio

// A softbox that is seen under this angle, with half its width and height as tangents.
fn softbox(d: vec3f, yaw: f32, pitch: f32, half: vec2f, edge: f32) -> f32 {
    let y = radians(yaw);
    let p = radians(pitch);
    let to = vec3f(sin(y) * cos(p), -cos(y) * cos(p), sin(p));
    let right = vec3f(cos(y), sin(y), 0.0);
    let up = cross(to, right);
    let along = dot(d, to);
    if along <= 0.01 {
        return 0.0;
    }
    let at = abs(vec2f(dot(d, right), dot(d, up)) / along);
    let corner = min(half.x, half.y) * 0.35;
    let q = at - half + corner;
    let distance = length(max(q, vec2f(0.0))) + min(max(q.x, q.y), 0.0) - corner;
    // Brighter in its middle, as a lamp behind cloth is.
    let glow = 1.12 - 0.3 * dot(at / half, at / half) * 0.5;
    return glow * (1.0 - smoothstep(-edge, edge, distance));
}

// The light from a direction: around and fill, then the key and the rim lamp, which cast shadows. The camera is at -Y.
// The strengths of the lamps are those of the suns of `photograph.py`, as softboxes.
fn studio(d: vec3f) -> vec3f {
    // A room that is lighter above and in front, so that metal has something to show.
    let height = d.z * 0.5 + 0.5;
    var around = mix(0.085, 0.30, smoothstep(0.05, 0.95, height));
    around += 0.05 * smoothstep(0.0, 1.0, -d.y);
    // A dark band low behind the model gives shape to the sides of what is round.
    around *= 1.0 - 0.35 * smoothstep(0.35, 0.95, abs(d.x)) * (1.0 - smoothstep(0.1, 0.6, abs(d.z)));
    around += 1.55 * softbox(d, 58.0, 12.0, vec2f(0.26, 0.55), 0.10);
    around += 1.1 * softbox(d, -128.0, 14.0, vec2f(0.12, 0.6), 0.08);
    let key = 6.4 * softbox(d, -35.0, 40.0, vec2f(0.32, 0.32), 0.07);
    let rim = 7.2 * softbox(d, 150.0, 35.0, vec2f(0.15, 0.45), 0.06);
    return vec3f(around, key, rim);
}

fn hammersley(i: u32, count: u32) -> vec2f {
    return vec2f((f32(i) + 0.5) / f32(count), f32(reverseBits(i)) * 2.3283064e-10);
}

fn frame(n: vec3f) -> mat3x3f {
    let other = select(vec3f(0.0, 0.0, 1.0), vec3f(1.0, 0.0, 0.0), abs(n.z) > 0.9);
    let t = normalize(cross(other, n));
    return mat3x3f(t, cross(n, t), n);
}

// Halfway directions as often as they are in a surface of this roughness (GGX).
fn facet(at: vec2f, alpha: f32) -> vec3f {
    let cosine = sqrt((1.0 - at.y) / (1.0 + (alpha * alpha - 1.0) * at.y));
    let sine = sqrt(max(0.0, 1.0 - cosine * cosine));
    return vec3f(cos(TAU * at.x) * sine, sin(TAU * at.x) * sine, cosine);
}

struct Screen {
    @builtin(position) place: vec4f,
    @location(0) uv: vec2f,
}

@vertex
fn vs_screen(@builtin(vertex_index) i: u32) -> Screen {
    let uv = vec2f(f32((i << 1u) & 2u), f32(i & 2u));
    return Screen(vec4f(uv * vec2f(2.0, -2.0) + vec2f(-1.0, 1.0), 0.0, 1.0), uv);
}

struct Bake {
    // The side of the cube, the roughness, and whether it is the light of a matt surface.
    face: u32,
    rough: f32,
    matt: u32,
}

@group(1) @binding(0) var<uniform> bake: Bake;

fn cube_direction(face: u32, uv: vec2f) -> vec3f {
    let p = uv * 2.0 - 1.0;
    switch face {
        case 0u: { return normalize(vec3f(1.0, -p.y, -p.x)); }
        case 1u: { return normalize(vec3f(-1.0, -p.y, p.x)); }
        case 2u: { return normalize(vec3f(p.x, 1.0, p.y)); }
        case 3u: { return normalize(vec3f(p.x, -1.0, -p.y)); }
        case 4u: { return normalize(vec3f(p.x, -p.y, 1.0)); }
        default: { return normalize(vec3f(-p.x, -p.y, -1.0)); }
    }
}

@fragment
fn fs_light(in: Screen) -> @location(0) vec4f {
    let n = cube_direction(bake.face, in.uv);
    let basis = frame(n);
    if bake.matt == 0u && bake.rough == 0.0 {
        return vec4f(studio(n), 1.0);
    }
    const COUNT = 1024u;
    var sum = vec3f(0.0);
    var all = 0.0;
    for (var i = 0u; i < COUNT; i++) {
        let at = hammersley(i, COUNT);
        if bake.matt == 1u {
            let r = sqrt(at.y);
            sum += studio(basis * vec3f(r * cos(TAU * at.x), r * sin(TAU * at.x), sqrt(1.0 - at.y)));
            all += 1.0;
        } else {
            let h = facet(at, bake.rough * bake.rough);
            let l = 2.0 * h.z * h - vec3f(0.0, 0.0, 1.0);
            if l.z > 0.0 {
                sum += studio(basis * l) * l.z;
                all += l.z;
            }
        }
    }
    return vec4f(sum / max(all, 1e-4), 1.0);
}

// How much a surface reflects: a factor of its colour, and what comes on top. Across the angle, down the roughness.
@fragment
fn fs_reflection(in: Screen) -> @location(0) vec4f {
    let nv = max(in.uv.x, 0.002);
    let alpha = max(in.uv.y * in.uv.y, 0.001);
    let v = vec3f(sqrt(1.0 - nv * nv), 0.0, nv);
    const COUNT = 512u;
    var sum = vec2f(0.0);
    for (var i = 0u; i < COUNT; i++) {
        let h = facet(hammersley(i, COUNT), alpha);
        let vh = max(dot(v, h), 1e-4);
        let l = 2.0 * vh * h - v;
        if l.z > 0.0 {
            let a2 = alpha * alpha;
            let mask = l.z * sqrt(nv * nv * (1.0 - a2) + a2) + nv * sqrt(l.z * l.z * (1.0 - a2) + a2);
            let part = 2.0 * l.z * vh / (h.z * mask);
            let edge = pow(1.0 - vh, 5.0);
            sum += part * vec2f(1.0 - edge, edge);
        }
    }
    return vec4f(sum / f32(COUNT), 0.0, 1.0);
}

// ---------------------------------------------------------------------------------------------- the model

struct Vertex {
    @location(0) position: vec3f,
    @location(1) normal: vec4f,
    @location(2) tangent: vec4f,
    @location(3) uv: vec4f,
    @location(4) color: vec4f,
}

struct Point {
    @builtin(position) place: vec4f,
    @location(0) position: vec3f,
    @location(1) normal: vec3f,
    @location(2) tangent: vec4f,
    @location(3) uv: vec4f,
    @location(4) color: vec4f,
}

@vertex
fn vs_model(in: Vertex) -> Point {
    let place = view.clip * vec4f(in.position, 1.0);
    return Point(place, in.position, in.normal.xyz, in.tangent, in.uv, in.color);
}

fn uv_of(slot: u32, uv: vec4f) -> vec2f {
    let origin = vec3f(select(uv.xy, uv.zw, (material.second & (1u << slot)) != 0u), 1.0);
    return vec2f(dot(material.maps[slot][0].xyz, origin), dot(material.maps[slot][1].xyz, origin));
}

@vertex
fn vs_depth(in: Vertex) -> @builtin(position) vec4f {
    return view.clip * vec4f(in.position, 1.0);
}

// For shadows and crevices: what is less than half there is not there.
@fragment
fn fs_cutout(in: Point) {
    cut_out(in);
}

fn cut_out(in: Point) {
    let alpha = material.base.a * in.color.a * textureSample(base_map, base_sampler, uv_of(0u, in.uv)).a;
    if alpha < select(0.5, material.cutoff, material.mode == 1u) || material.transmission > 0.0 {
        discard;
    }
}

fn dither(place: vec2f) -> f32 {
    return fract(52.9829189 * fract(dot(place, vec2f(0.06711056, 0.00583715))));
}

fn spiral(i: f32, count: f32, turn: f32) -> vec2f {
    let angle = i * 2.39996323 + turn;
    return sqrt((i + 0.5) / count) * vec2f(cos(angle), sin(angle));
}

// How much of a lamp is seen, 0 to 1. The lamp is wide, so a shadow is softer the farther it falls.
fn seen(layer: i32, position: vec3f, normal: vec3f, right: vec3f, up: vec3f, width: f32, turn: f32) -> f32 {
    let to = cross(right, up);
    let facing = dot(normal, to);
    // Off the surface, more where the light grazes it.
    let origin = position + normal * (0.004 + 0.008 * (1.0 - clamp(facing, 0.0, 1.0)));
    let at = vec2f(dot(origin, right), -dot(origin, up)) * 0.49 + 0.5;
    let depth = 0.5 - 0.49 * dot(origin, to);
    // The surface itself rises towards the lamp within the ring that is looked at.
    let slope = min(sqrt(max(0.0, 1.0 - facing * facing)) / max(facing, 0.12), 3.0);
    let side = f32(textureDimensions(shadows).x);
    const SEARCH = 0.10;
    var above = 0.0;
    var hits = 0.0;
    for (var i = 0; i < 16; i++) {
        let offset = spiral(f32(i), 16.0, turn) * SEARCH;
        let texel = vec2i(clamp(at + offset * 0.49, vec2f(0.0), vec2f(0.999)) * side);
        let gap = (depth - textureLoad(shadows, texel, layer, 0)) / 0.49;
        if gap > length(offset) * slope * 0.7 + 0.002 {
            above += gap;
            hits += 1.0;
        }
    }
    if hits == 0.0 {
        return 1.0;
    }
    let radius = clamp(above / hits * width, 0.0025, SEARCH * 1.6);
    var sum = 0.0;
    for (var i = 0; i < 24; i++) {
        let offset = spiral(f32(i), 24.0, turn) * radius;
        let bias = 0.49 * min(length(offset) * slope * 0.7, 0.12);
        sum += textureSampleCompareLevel(shadows, shadow_sampler, at + offset * 0.49, layer, depth - bias);
    }
    return sum / 24.0;
}

// Colours stay as they are up to 0.8, as in Blender's "Standard" view. What is brighter does not clip there, but bends:
// each channel by itself, so that hues shift as they do in "Standard".
fn tone(color: vec3f) -> vec3f {
    let bent = 1.0 - 0.04 / (max(color, vec3f(0.8)) - 0.6);
    return select(color, bent, color > vec3f(0.8));
}

// The crevice darkness at this pixel, only from neighbours of the same depth.
fn crevice(place: vec4f) -> f32 {
    let at = place.xy / view.turn.z - 0.5;
    let corner = floor(at);
    let part = at - corner;
    let last = vec2i(view.size.xy) - 1;
    var sum = 0.0;
    var all = 0.0;
    for (var i = 0; i < 4; i++) {
        let step = vec2i(i & 1, i >> 1);
        let found = textureLoad(crevices, clamp(vec2i(corner) + step, vec2i(0), last), 0).rg;
        let near = mix(1.0 - part, part, vec2f(step));
        let weight = (near.x * near.y + 0.001) * exp(-abs(found.g - place.z) * 60.0);
        sum += found.r * weight;
        all += weight;
    }
    return select(sum / all, 1.0, all < 1e-6);
}

struct Light {
    // Around, key and rim: how much of each gets here.
    matt: vec3f,
    around: f32,
    lamps: vec2f,
}

// The light that a surface of this roughness reflects towards the camera.
fn mirrored(r: vec3f, rough: f32, nv: f32, light: Light) -> f32 {
    let top = f32(textureNumLevels(gloss) - 1u);
    let found = textureSampleLevel(gloss, smooth_sampler, to_studio(r), rough * top).rgb;
    let around = clamp(pow(nv + light.around, exp2(-16.0 * rough - 1.0)) - 1.0 + light.around, 0.0, 1.0);
    return dot(found, vec3f(around, light.lamps));
}

// The studio turns with the camera, as the suns of the flat pictures do.
fn to_studio(d: vec3f) -> vec3f {
    let c = view.turn.x;
    let s = view.turn.y;
    return vec3f(c * d.x + s * d.y, c * d.y - s * d.x, d.z);
}

struct Shaded {
    // Of what lies behind, `cover` is hidden; the colour is already the part that is seen.
    color: vec3f,
    cover: f32,
    alpha: f32,
}

fn shade(in: Point, front: bool) -> Shaded {
    let base = material.base * in.color * textureSample(base_map, base_sampler, uv_of(0u, in.uv));
    let packed = textureSample(normal_map, normal_sampler, uv_of(1u, in.uv));
    let surface = textureSample(rough_map, rough_sampler, uv_of(2u, in.uv)).rg;
    let baked = textureSample(occlusion_map, occlusion_sampler, uv_of(3u, in.uv)).r;
    let glow = textureSample(emissive_map, emissive_sampler, uv_of(4u, in.uv)).rgb * material.emissive.rgb;
    let turned_x = dpdx(in.normal);
    let turned_y = dpdy(in.normal);
    let step_x = dpdx(in.position);
    let step_y = dpdy(in.position);

    let side = select(-1.0, 1.0, front);
    let smooth_normal = normalize(in.normal) * side;
    // As MikkTSpace wants it: not made square again.
    let bitangent = cross(in.normal, in.tangent.xyz) * in.tangent.w;
    let bump = (packed.xyz * 2.0 - 1.0) * vec3f(material.emissive.ww, 1.0);
    let v = view.away.xyz;
    var n = normalize(in.tangent.xyz * bump.x + bitangent * bump.y + in.normal * bump.z) * side;
    // A normal that looks away from the camera would mirror what is behind the surface.
    n = normalize(n + v * max(0.0, 0.02 - dot(n, v)));
    let nv = clamp(dot(n, v), 0.02, 1.0);

    let metal = material.metal * surface.g;
    let rough = clamp(material.rough * surface.r, 0.03, 1.0);
    // What is too fine for a pixel, of the normal map or the mesh, is roughness: else it would glitter.
    let spread = 2.0 * packed.a * packed.a * material.emissive.w * material.emissive.w
        + min(0.5 * (dot(turned_x, turned_x) + dot(turned_y, turned_y)), 0.18);
    let fine_rough = pow(min(pow(rough, 4.0) + spread, 1.0), 0.25);

    if material.unlit != 0u {
        return Shaded((base.rgb + glow) * base.a, base.a, base.a);
    }

    let flat_normal = normalize(cross(step_x, step_y));
    let facing = select(-flat_normal, flat_normal, dot(flat_normal, v) > 0.0);
    let turn = dither(in.place.xy) * TAU;
    let cracks = crevice(in.place);
    let key = seen(0, in.position, facing, view.key_right.xyz, view.key_up.xyz, 0.20, turn);
    let rim = seen(1, in.position, facing, view.rim_right.xyz, view.rim_up.xyz, 0.16, turn);
    let shut = mix(1.0, baked, material.occlusion) * cracks;
    var light: Light;
    light.around = shut;
    light.lamps = vec2f(key, rim);
    let matt = textureSampleLevel(soft, smooth_sampler, to_studio(n), 0.0).rgb;

    let colour = base.rgb * (1.0 - metal);
    let head_on = mix(material.specular.rgb, base.rgb, metal);
    let edge = mix(material.specular.a, 1.0, metal);
    let parts = textureSampleLevel(reflection, smooth_sampler, vec2f(nv, fine_rough), 0.0).rg;
    let once = head_on * parts.x + edge * parts.y;
    // Light that hits a rough metal more than once is not lost (Fdez-Aguera).
    let lost = 1.0 - parts.x - parts.y;
    let mean = head_on + (edge - head_on) / 21.0;
    let again = once * mean / (1.0 - lost * mean) * lost;
    let below = colour * (1.0 - once - again);

    // A light surface throws light into its own crevices.
    let a = 2.0404 * colour - 0.3324;
    let b = -4.7951 * colour + 0.6417;
    let c = 2.7552 * colour + 0.6903;
    let open = max(vec3f(shut), ((shut * a + b) * shut + c) * shut);
    let lit = matt.x * open + dot(matt.yz, light.lamps);

    let r = reflect(-v, n);
    // A bump cannot mirror what lies under its surface.
    let over = clamp(1.0 + 1.5 * dot(r, smooth_normal), 0.0, 1.0);
    var shine = once * mirrored(r, fine_rough, nv, light) * over * over + again * lit;
    var under = below * lit + glow;
    if material.clearcoat > 0.0 {
        let coat_nv = clamp(dot(smooth_normal, v), 0.02, 1.0);
        let coat_rough = clamp(material.clearcoat_rough, 0.03, 1.0);
        let coat = textureSampleLevel(reflection, smooth_sampler, vec2f(coat_nv, coat_rough), 0.0).rg;
        let share = material.clearcoat * (0.04 * coat.x + coat.y);
        let coat_light = mirrored(reflect(-v, smooth_normal), coat_rough, coat_nv, light);
        under *= 1.0 - share;
        shine = shine * (1.0 - share) + share * coat_light;
    }
    // Seen through: what lies behind, times the colour. Only its grey part can dim the picture behind; the rest is
    // made up as if the surroundings were behind it.
    let through = material.transmission * (1.0 - metal);
    let least = min(base.r, min(base.g, base.b));
    let clear = through * least * (1.0 - max(once.r, max(once.g, once.b)));
    under = under * (1.0 - through) + through * (base.rgb - least) * GREY;
    let color = tone(shine + under);
    return Shaded(color * base.a, base.a * (1.0 - clear), base.a);
}

@fragment
fn fs_solid(in: Point, @builtin(front_facing) front: bool) -> @location(0) vec4f {
    let found = shade(in, front);
    let sharp = fwidth(found.alpha);
    var cover = 1.0;
    if material.mode == 1u {
        cover = clamp((found.alpha - material.cutoff) / max(sharp, 1e-4) + 0.5, 0.0, 1.0);
        if cover < 0.02 {
            discard;
        }
    } else if material.mode == 2u && found.alpha < 0.99 {
        discard;
    }
    return vec4f(found.color / max(found.alpha, 1e-3), cover);
}

@fragment
fn fs_solid_plain(in: Point, @builtin(front_facing) front: bool) -> @location(0) vec4f {
    let found = shade(in, front);
    return vec4f(found.color / max(found.alpha, 1e-3), 1.0);
}

@fragment
fn fs_blend(in: Point, @builtin(front_facing) front: bool) -> @location(0) vec4f {
    let found = shade(in, front);
    if found.alpha >= 0.99 && material.transmission == 0.0 {
        discard;
    }
    return vec4f(found.color, found.cover);
}

// ---------------------------------------------------------------------------------------------- one model into another

struct Mate {
    @location(5) place: vec3f,
    // The last number is 1 in a piece that only this model has.
    @location(6) normal: vec4f,
}

struct Moving {
    @builtin(position) place: vec4f,
    @location(0) position: vec3f,
    @location(1) normal: vec3f,
    @location(2) tangent: vec4f,
    @location(3) uv: vec4f,
    @location(4) color: vec4f,
    @location(5) alone: f32,
}

fn moved(position: vec3f, mate: Mate) -> vec3f {
    let far = mix(view.change.x, view.change.y, mate.normal.w);
    return mix(position, mate.place, far) * view.place.w + view.place.xyz;
}

@vertex
fn vs_morph(in: Vertex, mate: Mate) -> Moving {
    let position = moved(in.position, mate);
    let mixed = mix(in.normal.xyz, mate.normal.xyz, view.change.x);
    let long = length(mixed);
    let normal = select(in.normal.xyz, mixed / max(long, 1e-4), long > 0.05);
    let place = view.clip * vec4f(position, 1.0);
    return Moving(place, position, normal, in.tangent, in.uv, in.color, mate.normal.w);
}

@vertex
fn vs_morph_depth(in: Vertex, mate: Mate) -> @builtin(position) vec4f {
    return view.clip * vec4f(moved(in.position, mate), 1.0);
}

fn still(in: Moving) -> Point {
    return Point(in.place, in.position, in.normal, in.tangent, in.uv, in.color);
}

@fragment
fn fs_morph_cutout(in: Moving) {
    cut_out(still(in));
}

// The samples that this model covers. The other one covers the rest, so that the two never fight for the same place.
// Together with the 2 x 2 pixels that become one there are 16 steps, and the noise makes them finer.
fn share(in: Moving) -> u32 {
    let low = view.change.z * (1.0 - in.alone);
    let high = max(view.change.w, in.alone);
    let pixel = vec2u(in.place.xy);
    let corner = f32((pixel.x & 1u) * 2u + ((pixel.x ^ pixel.y) & 1u)) + dither(floor(in.place.xy * 0.5));
    let steps = (vec4f(0.0, 8.0, 12.0, 4.0) + corner) / 16.0;
    let covered = vec4u(steps >= vec4f(low)) * vec4u(steps < vec4f(high));
    return dot(covered, vec4u(1u, 2u, 4u, 8u));
}

struct Shared {
    @location(0) color: vec4f,
    @builtin(sample_mask) samples: u32,
}

// Where a triangle has turned around on its way, the normal knows better which side is seen.
fn faces(in: Moving, front: bool) -> bool {
    let looks = dot(normalize(in.normal), view.away.xyz);
    return select(front, looks > 0.0, abs(looks) > 0.3);
}

@fragment
fn fs_morph(in: Moving, @builtin(front_facing) front: bool) -> Shared {
    let found = shade(still(in), faces(in, front));
    if (material.mode == 1u && found.alpha < material.cutoff) || (material.mode == 2u && found.alpha < 0.99) {
        discard;
    }
    return Shared(vec4f(found.color / max(found.alpha, 1e-3), 1.0), share(in));
}

@fragment
fn fs_morph_blend(in: Moving, @builtin(front_facing) front: bool) -> Shared {
    let found = shade(still(in), front);
    if found.alpha >= 0.99 && material.transmission == 0.0 {
        discard;
    }
    return Shared(vec4f(found.color, found.cover), share(in));
}

// ---------------------------------------------------------------------------------------------- crevices

@group(1) @binding(0) var depth_map: texture_depth_2d;

struct Spot {
    position: vec3f,
    there: bool,
}

// Right, up and towards the camera.
fn spot(at: vec2i) -> Spot {
    if any(at < vec2i(0)) || any(at >= vec2i(view.size.xy)) {
        return Spot(vec3f(0.0, 0.0, -4.0), false);
    }
    let depth = textureLoad(depth_map, at, 0);
    let place = (vec2f(at) + 0.5 - view.size.xy * 0.5) / view.size.z;
    return Spot(vec3f(place.x, -place.y, (0.5 - depth) / 0.49), depth < 1.0);
}

fn slope(at: vec2i, here: vec3f, step: vec2i) -> vec3f {
    let after = spot(at + step);
    let before = spot(at - step);
    let ahead = after.position - here;
    let behind = here - before.position;
    let use_after = after.there && (!before.there || abs(ahead.z) < abs(behind.z));
    return select(behind, ahead, use_after);
}

// How open the half ball over a pixel is (GTAO), and its depth.
@fragment
fn fs_crevice(in: Screen) -> @location(0) vec4f {
    let at = vec2i(in.place.xy);
    let here = spot(at);
    if !here.there {
        return vec4f(1.0, 1.0, 0.0, 0.0);
    }
    let n = normalize(cross(slope(at, here.position, vec2i(1, 0)), slope(at, here.position, vec2i(0, -1))));
    const REACH = 0.32;
    const SLICES = 3;
    const STEPS = 7;
    // 16 patterns, which the next pass joins again.
    let cell = vec2u(at) & vec2u(3u);
    let first = (f32((cell.x * 4u + cell.y * 9u + cell.x * cell.y * 2u) & 15u) + 0.5) / 16.0;
    let second = (f32((cell.x * 7u + cell.y * 3u + 5u) & 15u) + 0.5) / 16.0;
    let reach = clamp(REACH * view.size.z, 3.0, 220.0);
    let far = reach / view.size.z;
    var open = 0.0;
    for (var i = 0; i < SLICES; i++) {
        let angle = (f32(i) + first) * PI / f32(SLICES);
        let line = vec2f(cos(angle), sin(angle));
        let axis = vec3f(line.y, -line.x, 0.0);
        let flat_n = n - axis * dot(n, axis);
        let share = max(length(flat_n), 1e-4);
        let tilt = sign(dot(flat_n.xy, line)) * acos(clamp(flat_n.z / share, -1.0, 1.0));
        let low = vec2f(cos(tilt + PI * 0.5), cos(tilt - PI * 0.5));
        var top = low;
        for (var j = 0; j < STEPS; j++) {
            let part = (f32(j) + second) / f32(STEPS);
            let offset = line * (1.0 + part * part * reach);
            let pixels = vec2i(round(vec2f(offset.x, -offset.y)));
            let ahead = spot(at + pixels);
            let behind = spot(at - pixels);
            let to = array(ahead.position - here.position, behind.position - here.position);
            let long = max(vec2f(length(to[0]), length(to[1])), vec2f(1e-5));
            let rise = vec2f(to[0].z, to[1].z) / long;
            let near = clamp(1.0 - (long / far) * (long / far), vec2f(0.0), vec2f(1.0));
            let known = vec2f(f32(ahead.there), f32(behind.there));
            top = max(top, mix(low, rise, near * known));
        }
        // `x` is the side that `line` points to.
        let ends = vec2f(acos(clamp(top.x, -1.0, 1.0)), -acos(clamp(top.y, -1.0, 1.0)));
        let arcs = (cos(tilt) + 2.0 * ends * sin(tilt) - cos(2.0 * ends - tilt)) * 0.25;
        open += share * (arcs.x + arcs.y);
    }
    return vec4f(clamp(open / f32(SLICES), 0.0, 1.0), textureLoad(depth_map, at, 0), 0.0, 0.0);
}

@group(1) @binding(0) var picture: texture_2d<f32>;

@fragment
fn fs_smooth(in: Screen) -> @location(0) vec4f {
    let at = vec2i(in.place.xy);
    let last = vec2i(view.size.xy) - 1;
    let here = textureLoad(picture, at, 0).rg;
    var sum = 0.0;
    var all = 0.0;
    for (var y = -2; y < 2; y++) {
        for (var x = -2; x < 2; x++) {
            let found = textureLoad(picture, clamp(at + vec2i(x, y), vec2i(0), last), 0).rg;
            let weight = exp(-abs(found.g - here.g) * 90.0);
            sum += found.r * weight;
            all += weight;
        }
    }
    return vec4f(sum / all, here.g, 0.0, 0.0);
}

// ---------------------------------------------------------------------------------------------- the ground

struct Ground {
    @builtin(position) place: vec4f,
    @location(0) uv: vec2f,
}

@vertex
fn vs_ground(@builtin(vertex_index) i: u32) -> Ground {
    let corner = vec2f(f32(i & 1u), f32(i >> 1u));
    let half = view.size.w;
    let position = vec3f((corner * 2.0 - 1.0) * half, view.turn.w);
    var place = view.clip * vec4f(position, 1.0);
    // Behind everything, also where it leaves the ball.
    place.z = 1.0;
    return Ground(place, corner);
}

// Where the model stands: only the light from all around that it keeps off the ground.
@fragment
fn fs_ground(in: Ground) -> @location(0) vec4f {
    let shadow = textureSample(picture, ground_sampler, in.uv).r * view.away.w;
    // Fine noise, else its soft end shows steps.
    let noise = (dither(in.place.xy) - 0.5) * 0.016;
    return vec4f(0.0, 0.0, 0.0, clamp(shadow + noise * smoothstep(0.0, 0.01, shadow), 0.0, 1.0));
}

@group(1) @binding(1) var ground_sampler: sampler;

// The shadow on the ground, from the depth of the model seen from below. `size.x` is the side of the map.
@fragment
fn fs_ground_bake(in: Screen) -> @location(0) vec4f {
    let here = in.place.xy;
    let half = view.size.w;
    let texels = view.size.x / (2.0 * half);
    var hidden = 0.0;
    const LINES = 64;
    const RINGS = 8;
    for (var i = 0; i < LINES; i++) {
        let angle = (f32(i) + 0.5) * TAU / f32(LINES);
        let line = vec2f(cos(angle), sin(angle));
        for (var j = 0; j < RINGS; j++) {
            // Each of these directions brings the same light to flat ground.
            let sine = sqrt((f32(j) + 0.5) / f32(RINGS));
            let rise = sqrt(1.0 - sine * sine) / sine;
            for (var k = 1; k <= 20; k++) {
                let far = f32(k * k) * 0.0032;
                let at = here + line * far * texels;
                if any(at < vec2f(0.0)) || any(at >= view.size.xx) {
                    break;
                }
                let height = textureLoad(depth_map, vec2i(at), 0) * 2.04 - 0.01;
                if height < min(far * rise + 0.01, 2.0) {
                    hidden += 1.0;
                    break;
                }
            }
        }
    }
    // Darkest where it touches, and gone before the border.
    let part = hidden / f32(LINES * RINGS);
    let fade = 1.0 - smoothstep(0.35, 1.0, length(in.uv * 2.0 - 1.0));
    return vec4f(part * sqrt(part) * fade, 0.0, 0.0, 1.0);
}

// ---------------------------------------------------------------------------------------------- the picture

@fragment
fn fs_picture(in: Screen) -> @location(0) vec4f {
    let count = i32(view.turn.z);
    let first = vec2i(in.place.xy) * count;
    var sum = vec3f(0.0);
    for (var y = 0; y < count; y++) {
        for (var x = 0; x < count; x++) {
            sum += textureLoad(picture, first + vec2i(x, y), 0).rgb;
        }
    }
    return vec4f(sum / f32(count * count), 1.0);
}
