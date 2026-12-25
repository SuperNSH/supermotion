use crate::picture::Picture;

type Vec3 = [f32; 3];

const SAMPLES_PER_SIDE: usize = 3;
const MARCH_STEPS: usize = 256;
const HIT_DISTANCE: f32 = 0.001;
const CAMERA_DISTANCE: f32 = 6.0;
const FAR: f32 = 9.0;
const STEP_PER_FRAME: f32 = 0.03;

#[derive(Clone, Copy, PartialEq)]
enum Material {
    Skin,
    Hair,
    Shirt,
}

pub fn draw(name: &str, width: usize, height: usize, frame: Option<usize>) -> Picture {
    let mut rgb = Vec::with_capacity(width * height * 3);
    let mut truth = Vec::with_capacity(width * height);
    for y in 0..height {
        for x in 0..width {
            let (colour, coverage) = pixel(x, y, width, height, frame);
            let grain = (noise(x, y) - 0.5) * 0.02;
            rgb.extend(colour.map(|value| to_level(value.max(0.0).sqrt() + grain)));
            truth.push(to_level(coverage));
        }
    }
    Picture { name: name.to_owned(), width, height, rgb, truth: Some(truth) }
}

fn to_level(value: f32) -> u8 {
    (value.clamp(0.0, 1.0) * 255.0).round() as u8
}

fn pixel(x: usize, y: usize, width: usize, height: usize, frame: Option<usize>) -> (Vec3, f32) {
    let samples = SAMPLES_PER_SIDE * SAMPLES_PER_SIDE;
    let mut colour = [0.0; 3];
    let mut hits = 0;
    for sample in 0..samples {
        let offset = |index: usize| (index as f32 + 0.5) / SAMPLES_PER_SIDE as f32;
        let across = x as f32 + offset(sample % SAMPLES_PER_SIDE) - width as f32 / 2.0;
        let down = y as f32 + offset(sample / SAMPLES_PER_SIDE) - height as f32 / 2.0;
        let (u, v) = (across / height as f32 * 2.0, -down / height as f32 * 2.0);
        let person = frame.and_then(|frame| person(u, v, frame));
        hits += usize::from(person.is_some());
        colour = add(colour, person.unwrap_or_else(|| room(u, v)));
    }
    (scale(colour, 1.0 / samples as f32), hits as f32 / samples as f32)
}

fn person(u: f32, v: f32, frame: usize) -> Option<Vec3> {
    let direction = normalize([u, v, -CAMERA_DISTANCE * 0.62]);
    let origin = [-STEP_PER_FRAME * frame as f32, 0.0, CAMERA_DISTANCE];
    let mut travelled = 0.0;
    for _ in 0..MARCH_STEPS {
        let point = add(origin, scale(direction, travelled));
        let (distance, material) = body(point);
        if distance < HIT_DISTANCE {
            return Some(shade(point, material));
        }
        travelled += distance * 0.8;
        if travelled > FAR {
            return None;
        }
    }
    None
}

fn body(point: Vec3) -> (f32, Material) {
    let mirrored = [point[0].abs(), point[1], point[2]];
    let skull = ellipsoid(point, [0.0, 0.52, 0.0], [0.40, 0.50, 0.44]);
    let jaw = ellipsoid(point, [0.0, 0.28, 0.08], [0.29, 0.32, 0.32]);
    let nose = ellipsoid(point, [0.0, 0.42, 0.45], [0.055, 0.12, 0.09]);
    let ear = ellipsoid(mirrored, [0.41, 0.45, -0.02], [0.05, 0.11, 0.07]);
    let neck = capsule(point, [0.0, 0.15, -0.06], [0.0, -0.40, -0.10], 0.19);
    let face = blend(blend(skull, jaw, 0.12), nose, 0.05);
    let skin = blend(blend(face, ear, 0.03), neck, 0.06);

    let cap = ellipsoid(point, [0.0, 0.60, -0.06], [0.45, 0.51, 0.47]);
    let fringe = 0.72 - point[1] - point[0] * 0.18 + (point[2] - 0.30) * 0.45;
    let hair = cap.max(fringe.min(point[2] + 0.02));

    let chest = ellipsoid(point, [0.0, -1.35, -0.10], [0.78, 0.98, 0.42]);
    let shoulder = capsule(mirrored, [0.30, -0.62, -0.10], [0.80, -0.78, -0.10], 0.23);
    let arm = capsule(mirrored, [0.84, -0.80, -0.10], [0.98, -1.80, 0.0], 0.20);
    let shirt = blend(blend(chest, shoulder, 0.15), arm, 0.08);

    [(hair, Material::Hair), (shirt, Material::Shirt)]
        .into_iter()
        .fold((skin, Material::Skin), |near, next| if next.0 < near.0 { next } else { near })
}

fn shade(point: Vec3, material: Material) -> Vec3 {
    let normal = normal(point);
    let key = dot(normal, normalize([-0.55, 0.65, 0.75])).max(0.0);
    let fill = dot(normal, normalize([0.80, 0.10, 0.50])).max(0.0);
    let rim = (1.0 - normal[2].max(0.0)) * 0.12;
    let light = 0.16 + key * 0.80 + fill * 0.22 + rim;
    scale(surface(point, material), light)
}

fn surface(point: Vec3, material: Material) -> Vec3 {
    const SKIN: Vec3 = [0.66, 0.38, 0.27];
    match material {
        Material::Hair => {
            let strand = (point[0] * 60.0 + point[1] * 9.0).rem_euclid(1.0);
            scale([0.075, 0.042, 0.027], 0.75 + strand * 0.5)
        }
        Material::Shirt => {
            let stripe = (point[1] * 9.0).rem_euclid(1.0) < 0.22;
            if stripe { [0.55, 0.57, 0.60] } else { [0.05, 0.11, 0.24] }
        }
        Material::Skin if point[2] > 0.15 => {
            let across = point[0].abs();
            let inside = |centre: [f32; 2], radius: [f32; 2]| {
                let x = (across - centre[0]) / radius[0];
                let y = (point[1] - centre[1]) / radius[1];
                x * x + y * y < 1.0
            };
            if inside([0.155, 0.545], [0.020, 0.022]) {
                [0.01, 0.01, 0.01]
            } else if inside([0.155, 0.545], [0.034, 0.034]) {
                [0.12, 0.07, 0.04]
            } else if inside([0.155, 0.545], [0.070, 0.034]) {
                [0.80, 0.78, 0.75]
            } else if inside([0.160, 0.650], [0.095, 0.018]) {
                [0.09, 0.05, 0.03]
            } else if inside([0.0, 0.215], [0.115, 0.028]) {
                [0.46, 0.13, 0.12]
            } else {
                SKIN
            }
        }
        Material::Skin => SKIN,
    }
}

fn room(u: f32, v: f32) -> Vec3 {
    let wall = scale([0.40, 0.36, 0.30], 0.75 + v * 0.22 - u * 0.10);
    let window = soft_box(u, v, [-1.05, 0.45], [0.34, 0.46], 0.10);
    let shelf = soft_box(u, v, [1.05, -0.05], [0.42, 0.10], 0.09);
    let plant = soft_disc(u, v, [0.82, 0.30], 0.26, 0.14);
    let lamp = soft_disc(u, v, [-0.62, -0.38], 0.12, 0.10);
    let lit = mix(wall, [0.86, 0.92, 0.97], window);
    let furnished = mix(lit, [0.16, 0.09, 0.05], shelf);
    let green = mix(furnished, [0.08, 0.19, 0.07], plant);
    mix(green, [0.90, 0.60, 0.24], lamp * 0.8)
}

fn soft_box(u: f32, v: f32, centre: [f32; 2], half: [f32; 2], blur: f32) -> f32 {
    let across = 1.0 - ramp(half[0] - blur, half[0] + blur, (u - centre[0]).abs());
    across * (1.0 - ramp(half[1] - blur, half[1] + blur, (v - centre[1]).abs()))
}

fn soft_disc(u: f32, v: f32, centre: [f32; 2], radius: f32, blur: f32) -> f32 {
    let (x, y) = (u - centre[0], v - centre[1]);
    1.0 - ramp(radius - blur, radius + blur, (x * x + y * y).sqrt())
}

fn ramp(from: f32, to: f32, value: f32) -> f32 {
    let t = ((value - from) / (to - from)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn noise(x: usize, y: usize) -> f32 {
    let mut bits = (x as u32).wrapping_mul(0x9E37_79B1) ^ (y as u32).wrapping_mul(0x85EB_CA77);
    bits = (bits ^ (bits >> 15)).wrapping_mul(0xC2B2_AE3D);
    bits ^= bits >> 13;
    (bits >> 16) as f32 / 65535.0
}

fn normal(point: Vec3) -> Vec3 {
    const STEP: f32 = 0.002;
    normalize(std::array::from_fn(|axis| {
        let mut ahead = point;
        let mut behind = point;
        ahead[axis] += STEP;
        behind[axis] -= STEP;
        body(ahead).0 - body(behind).0
    }))
}

fn ellipsoid(point: Vec3, centre: Vec3, radii: Vec3) -> f32 {
    let local = subtract(point, centre);
    let scaled = length(std::array::from_fn(|axis| local[axis] / radii[axis]));
    let slope = length(std::array::from_fn(|axis| local[axis] / (radii[axis] * radii[axis])));
    if slope == 0.0 { -radii[0].min(radii[1]).min(radii[2]) } else { scaled * (scaled - 1.0) / slope }
}

fn capsule(point: Vec3, from: Vec3, to: Vec3, radius: f32) -> f32 {
    let (along, bone) = (subtract(point, from), subtract(to, from));
    let t = (dot(along, bone) / dot(bone, bone)).clamp(0.0, 1.0);
    length(subtract(along, scale(bone, t))) - radius
}

fn blend(a: f32, b: f32, width: f32) -> f32 {
    let overlap = (width - (a - b).abs()).max(0.0) / width;
    a.min(b) - overlap * overlap * width * 0.25
}

fn mix(a: Vec3, b: Vec3, t: f32) -> Vec3 {
    add(scale(a, 1.0 - t), scale(b, t))
}

fn add(a: Vec3, b: Vec3) -> Vec3 {
    std::array::from_fn(|axis| a[axis] + b[axis])
}

fn subtract(a: Vec3, b: Vec3) -> Vec3 {
    std::array::from_fn(|axis| a[axis] - b[axis])
}

fn scale(a: Vec3, factor: f32) -> Vec3 {
    a.map(|value| value * factor)
}

fn dot(a: Vec3, b: Vec3) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn length(a: Vec3) -> f32 {
    dot(a, a).sqrt()
}

fn normalize(a: Vec3) -> Vec3 {
    scale(a, 1.0 / length(a))
}
