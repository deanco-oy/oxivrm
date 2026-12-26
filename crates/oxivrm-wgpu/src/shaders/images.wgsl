// Makes the smaller copies of an image and compresses it to BC7. The results are those of
// `Tables::halve` in texture.rs and of bc7.rs, which has the explanations.

struct Params {
    // Pixels of the level that is read.
    size: vec2u,
    // Where the compressed level starts, and how far apart its rows are, both in blocks.
    start: u32,
    row: u32,
    // Where to report.
    slot: u32,
    level: u32,
}

struct Report {
    // The first pixel, and how many groups have others.
    first: u32,
    differs: atomic<u32>,
    // How many blocks of the largest level lost a visible amount of color.
    damaged: atomic<u32>,
}

@group(0) @binding(0) var<uniform> params: Params;
@group(0) @binding(1) var source: texture_2d<f32>;
@group(0) @binding(2) var<storage, read_write> reports: array<Report>;
@group(1) @binding(0) var<storage, read_write> blocks: array<vec4u>;

// For `halve`, which has no blocks.
@group(1) @binding(0) var smaller: texture_storage_2d<rgba8unorm, write>;
// 256 brightnesses by color, then 4096 colors by brightness.
@group(1) @binding(1) var<storage, read> tables: array<f32>;

fn load(at: vec2u) -> vec4f {
    return round(textureLoad(source, min(at, params.size - 1), 0) * 255.0);
}

@compute @workgroup_size(8, 8)
fn halve(@builtin(global_invocation_id) id: vec3u) {
    if any(id.xy >= max(params.size / 2, vec2u(1))) {
        return;
    }
    var sum = vec3f();
    var alpha = 0.0;
    for (var i = 0u; i < 4; i++) {
        let pixel = load(id.xy * 2 + vec2u(i & 1, i >> 1));
        sum += vec3f(tables[u32(pixel.x)], tables[u32(pixel.y)], tables[u32(pixel.z)]);
        alpha += pixel.w;
    }
    let at = vec3u(floor(sum * 0.25 * 4095.0 + 0.5)) + 256;
    let color = vec4f(tables[at.x], tables[at.y], tables[at.z], floor((alpha + 2.0) / 4.0));
    textureStore(smaller, id.xy, color / 255.0);
}

var<workgroup> found: atomic<u32>;

@compute @workgroup_size(8, 8)
fn inspect(@builtin(global_invocation_id) id: vec3u, @builtin(local_invocation_index) index: u32) {
    let first = load(vec2u());
    if all(id.xy == vec2u()) {
        reports[params.slot].first = pack4x8unorm(first / 255.0);
    }
    if any(load(id.xy) != first) && atomicExchange(&found, 1u) == 0 {
        atomicAdd(&reports[params.slot].differs, 1u);
    }
}

// The three kinds of lines: all channels with 16 steps, and colors or transparency with 4.
const ALL = 0u;
const COLORS = 1u;
const ALPHAS = 2u;
const FINE = array<u32, 16>(0, 4, 9, 13, 17, 21, 26, 30, 34, 38, 43, 47, 51, 55, 60, 64);
const COARSE = array<u32, 4>(0, 21, 43, 64);
const VISIBLE = 16.0 * 192.0;

struct Line {
    from_: vec4u,
    to: vec4u,
    steps: array<u32, 16>,
    error: f32,
}

var<private> pixels: array<vec4f, 16>;
var<private> opaque: bool;
var<private> bits: vec4u;
var<private> count: u32;

fn last_step(kind: u32) -> u32 {
    return select(3u, 15u, kind == ALL);
}

fn share_of(kind: u32, step: u32) -> u32 {
    if kind == ALL {
        return FINE[step];
    }
    return COARSE[step];
}

fn pixel_of(kind: u32, i: u32) -> vec4f {
    switch kind {
        case COLORS: { return vec4f(pixels[i].xyz, 0.0); }
        case ALPHAS: { return vec4f(0.0, 0.0, 0.0, pixels[i].w); }
        default: { return pixels[i]; }
    }
}

fn widen(seven: vec4u) -> vec4u {
    return (seven << vec4u(1)) | (seven >> vec4u(6));
}

fn between(from_: vec4u, to: vec4u, share: u32) -> vec4u {
    return (from_ * (64 - share) + to * share + 32) >> vec4u(6);
}

fn nearest(kind: u32, color: vec4f) -> vec4u {
    switch kind {
        case COLORS: {
            return widen(vec4u(clamp(floor(color * (127.0 / 255.0) + 0.5), vec4f(), vec4f(127.0))));
        }
        case ALPHAS: { return vec4u(clamp(floor(color + 0.5), vec4f(), vec4f(255.0))); }
        default: {
            let even = clamp(floor(color * 0.5 + 0.5), vec4f(), vec4f(127.0)) * 2.0;
            let odd = clamp(floor((color - 1.0) * 0.5 + 0.5), vec4f(), vec4f(127.0)) * 2.0 + 1.0;
            let gaps = vec2f(dot(even - color, even - color), dot(odd - color, odd - color));
            return vec4u(select(even, odd, opaque || gaps.y <= gaps.x));
        }
    }
}

fn through(kind: u32, from_: vec4u, to: vec4u) -> Line {
    var line = Line(from_, to, array<u32, 16>(), 0.0);
    let last = f32(last_step(kind));
    let start = vec4f(from_);
    let along = vec4f(to) - start;
    let scale = last / max(dot(along, along), 1e-6);
    for (var i = 0u; i < 16; i++) {
        let pixel = pixel_of(kind, i);
        let step = u32(clamp(dot(pixel - start, along) * scale + 0.5, 0.0, last));
        let gap = pixel - vec4f(between(from_, to, share_of(kind, step)));
        line.error += dot(gap, gap);
        line.steps[i] = step;
    }
    return line;
}

fn fit(kind: u32) -> Line {
    var mean = vec4f();
    for (var i = 0u; i < 16; i++) {
        mean += pixel_of(kind, i);
    }
    mean /= 16.0;
    var spread = mat4x4f();
    for (var i = 0u; i < 16; i++) {
        let d = pixel_of(kind, i) - mean;
        spread += mat4x4f(d * d.x, d * d.y, d * d.z, d * d.w);
    }
    var direction = vec4f();
    var widest = -1.0;
    for (var i = 0u; i < 4; i++) {
        let size = dot(spread[i], spread[i]);
        if size >= widest {
            widest = size;
            direction = spread[i];
        }
    }
    for (var i = 0u; i < 4; i++) {
        let next = spread * direction;
        let size = length(next);
        direction = select(vec4f(), next / max(size, 1e-30), size > 0.0);
    }
    var low = 0.0;
    var high = 0.0;
    for (var i = 0u; i < 16; i++) {
        let along = dot(pixel_of(kind, i) - mean, direction);
        low = min(low, along);
        high = max(high, along);
    }
    var best = through(kind, nearest(kind, mean + direction * low), nearest(kind, mean + direction * high));
    for (var round = 0u; round < 3; round++) {
        var aa = 0.0;
        var ab = 0.0;
        var bb = 0.0;
        var a = vec4f();
        var b = vec4f();
        for (var i = 0u; i < 16; i++) {
            let t = f32(share_of(kind, best.steps[i])) / 64.0;
            aa += (1.0 - t) * (1.0 - t);
            ab += (1.0 - t) * t;
            bb += t * t;
            a += pixel_of(kind, i) * (1.0 - t);
            b += pixel_of(kind, i) * t;
        }
        let determinant = aa * bb - ab * ab;
        if determinant < 1e-3 {
            break;
        }
        let from_ = nearest(kind, (a * bb - b * ab) / determinant);
        let next = through(kind, from_, nearest(kind, (b * aa - a * ab) / determinant));
        if next.error >= best.error {
            break;
        }
        best = next;
    }
    return best;
}

fn put(value: u32, length: u32) {
    let word = count / 32;
    let shift = count % 32;
    bits[word] |= value << shift;
    if shift + length > 32 {
        bits[word + 1] |= value >> (32 - shift);
    }
    count += length;
}

fn turn(line: ptr<function, Line>, last: u32) {
    if (*line).steps[0] > last / 2 {
        for (var i = 0u; i < 16; i++) {
            (*line).steps[i] = last - (*line).steps[i];
        }
        let from_ = (*line).from_;
        (*line).from_ = (*line).to;
        (*line).to = from_;
    }
}

fn put_steps(line: ptr<function, Line>, length: u32) {
    put((*line).steps[0], length - 1);
    for (var i = 1u; i < 16; i++) {
        put((*line).steps[i], length);
    }
}

fn put_apart(colors: ptr<function, Line>, alphas: ptr<function, Line>) {
    turn(colors, 3);
    turn(alphas, 3);
    put(1 << 5, 8);
    for (var c = 0u; c < 3; c++) {
        put((*colors).from_[c] >> 1, 7);
        put((*colors).to[c] >> 1, 7);
    }
    put((*alphas).from_.w, 8);
    put((*alphas).to.w, 8);
    put_steps(colors, 2);
    put_steps(alphas, 2);
}

fn put_flat(color: vec4u) {
    var steps = array<u32, 16>();
    for (var i = 0u; i < 16; i++) {
        steps[i] = 1;
    }
    var colors = Line(color, color, steps, 0.0);
    var alphas = colors;
    // Backward, so that the first pair that fits stays.
    let near = color / 2;
    for (var i = 6u; i > 0; i--) {
        let a = max(near, vec4u(1)) - 1 + (i - 1) / 3;
        let b = a + (i - 1) % 3;
        let from_ = widen(a);
        let to = widen(b);
        let fits = (a <= near) & (b <= vec4u(127)) & (between(from_, to, COARSE[1]) == color);
        colors.from_ = select(colors.from_, from_, fits);
        colors.to = select(colors.to, to, fits);
    }
    put_apart(&colors, &alphas);
}

// Smaller groups than 64 leave a part of some GPUs idle.
@compute @workgroup_size(8, 8)
fn compress(@builtin(global_invocation_id) id: vec3u) {
    let size = (params.size + 3) / 4;
    if any(id.xy >= size) {
        return;
    }
    var flat_ = true;
    var alpha_varies = false;
    opaque = true;
    for (var i = 0u; i < 16; i++) {
        pixels[i] = load(id.xy * 4 + vec2u(i & 3, i >> 2));
        flat_ &= all(pixels[i] == pixels[0]);
        alpha_varies |= pixels[i].w != pixels[0].w;
        opaque &= pixels[i].w == 255.0;
    }
    var error = 0.0;
    if flat_ {
        put_flat(vec4u(pixels[0]));
    } else {
        var together = fit(ALL);
        error = together.error;
        if alpha_varies {
            var colors = fit(COLORS);
            var alphas = fit(ALPHAS);
            if colors.error + alphas.error < error {
                error = colors.error + alphas.error;
                put_apart(&colors, &alphas);
            }
        }
        if count == 0 {
            turn(&together, 15);
            put(1 << 6, 7);
            for (var c = 0u; c < 4; c++) {
                put(together.from_[c] >> 1, 7);
                put(together.to[c] >> 1, 7);
            }
            put(together.from_.x & 1, 1);
            put(together.to.x & 1, 1);
            put_steps(&together, 4);
        }
    }
    blocks[params.start + id.y * params.row + id.x] = bits;
    if params.level == 0 && error > VISIBLE {
        atomicAdd(&reports[params.slot].damaged, 1u);
    }
}
