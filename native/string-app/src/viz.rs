use std::cell::RefCell;
use std::f32::consts::TAU;
use std::sync::{Arc, LazyLock};

use egui::emath::Rot2;
use egui::epaint::Vertex;
use egui::{Color32, Mesh, Painter, Pos2, Shape, TextureId, Vec2, pos2, vec2};
use string_audio::BANDS;

use crate::theme::Tint;

const POINTS: usize = 128;
const STEPS: usize = 3;
const EDGE_LEN: usize = POINTS * STEPS;
const TICKS: usize = 96;

static UNIT128: LazyLock<[Vec2; POINTS]> =
    LazyLock::new(|| std::array::from_fn(|i| Vec2::angled(TAU * i as f32 / POINTS as f32)));

static UNIT96: LazyLock<[Vec2; TICKS]> =
    LazyLock::new(|| std::array::from_fn(|i| Vec2::angled(TAU * i as f32 / TICKS as f32)));

/// Precomputed (sin(3a), cos(3a), sin(5a), cos(5a)) for ring wobble angle-addition identities.
static WOBBLE128: LazyLock<[(f32, f32, f32, f32); POINTS]> = LazyLock::new(|| {
    std::array::from_fn(|i| {
        let a = TAU * i as f32 / POINTS as f32;
        let (s3, c3) = (3.0 * a).sin_cos();
        let (s5, c5) = (5.0 * a).sin_cos();
        (s3, c3, s5, c5)
    })
});

static MIRRORED128: LazyLock<[usize; POINTS]> =
    LazyLock::new(|| std::array::from_fn(|i| mirrored(i, POINTS)));

static MIRRORED96: LazyLock<[usize; TICKS]> =
    LazyLock::new(|| std::array::from_fn(|i| mirrored(i, TICKS)));

static GLOW_INDICES: LazyLock<Vec<u32>> = LazyLock::new(|| {
    let mut idx = Vec::with_capacity(POINTS * 6);
    for i in 0..POINTS {
        let a = (i * 2) as u32;
        let b = (((i + 1) % POINTS) * 2) as u32;
        idx.extend_from_slice(&[a, b, a + 1, a + 1, b, b + 1]);
    }
    idx
});

static SPECTRUM_INDICES: LazyLock<Vec<u32>> = LazyLock::new(|| {
    let mut idx = Vec::with_capacity(EDGE_LEN * 27);
    for i in 0..EDGE_LEN {
        let a = (i * 7) as u32;
        let b = (((i + 1) % EDGE_LEN) * 7) as u32;
        idx.extend_from_slice(&[a, a + 1, b + 1]);
        for j in 2..6 {
            idx.extend_from_slice(&[a + j, b + j, a + j + 1, a + j + 1, b + j, b + j + 1]);
        }
    }
    idx
});

static SHADOW_INDICES: LazyLock<Vec<u32>> = LazyLock::new(|| {
    let mut idx = Vec::with_capacity(POINTS * 24);
    for i in 0..POINTS {
        let a = (i * 5) as u32;
        let b = (((i + 1) % POINTS) * 5) as u32;
        for j in 0..4 {
            idx.extend_from_slice(&[a + j, b + j, a + j + 1, a + j + 1, b + j, b + j + 1]);
        }
    }
    idx
});

static DISC_INDICES: LazyLock<Vec<u32>> = LazyLock::new(|| {
    let mut idx = Vec::with_capacity(POINTS * 3);
    for i in 0..POINTS {
        idx.extend_from_slice(&[0, 1 + i as u32, 1 + ((i + 1) % POINTS) as u32]);
    }
    idx
});

struct Spark {
    dir: Vec2,
    radius: f32,
    speed: f32,
    life: f32,
    decay: f32,
    size: f32,
}

pub struct Viz {
    pub tint: Tint,
    pub level: [f32; BANDS],
    slow: [f32; BANDS],
    energy: f32,
    pulse: f32,
    average: f32,
    last_beat: f32,
    spin: f32,
    velocity: f32,
    time: f32,
    sparks: Vec<Spark>,
    rng: u32,
    shadow_cache: RefCell<Option<(Pos2, f32, Arc<Mesh>)>>,
}

impl Default for Viz {
    fn default() -> Self {
        Self {
            tint: Tint::Mono,
            level: [0.0; BANDS],
            slow: [0.0; BANDS],
            energy: 0.0,
            pulse: 0.0,
            average: 0.2,
            last_beat: 0.0,
            spin: 0.0,
            velocity: 0.0,
            time: 0.0,
            sparks: Vec::with_capacity(229),
            rng: 0x5232ad41,
            shadow_cache: RefCell::new(None),
        }
    }
}

fn random(seed: &mut u32) -> f32 {
    *seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
    (*seed >> 8) as f32 / 16777216.0
}

impl Viz {
    pub fn step(&mut self, raw: &[f32; BANDS], playing: bool, dt: f32) {
        let k = (dt * 60.0).min(1.0);
        self.time += dt;
        self.energy = 0.0;
        for (i, (&input, level)) in raw.iter().zip(&mut self.level).enumerate() {
            let target = if playing {
                input.powf(1.5) * (1.0 + i as f32 / 64.0 * 0.55)
            } else {
                0.0
            };
            *level += (target - *level) * if target > *level { 0.55 } else { 0.11 } * k;
            self.slow[i] += (*level - self.slow[i]) * 0.06 * k;
            self.energy += *level / BANDS as f32;
        }
        let bass = self.level[..5].iter().sum::<f32>() / 5.0;
        self.average += (bass - self.average) * 0.02 * k;
        if playing && bass > 0.28 && bass > self.average * 1.32 && self.time - self.last_beat > 0.23
        {
            self.last_beat = self.time;
            self.pulse = 1.0;
            for _ in 0..9 {
                let mut next = || random(&mut self.rng);
                self.sparks.push(Spark {
                    dir: Vec2::angled(next() * TAU),
                    radius: 1.02 + next() * 0.05,
                    speed: 0.18 + next() * 0.35,
                    life: 1.0,
                    decay: 0.45 + next() * 0.5,
                    size: 0.6 + next() * 1.5,
                });
            }
            self.sparks.drain(..self.sparks.len().saturating_sub(220));
        }
        if !self.sparks.is_empty() {
            let rot = Rot2::from_angle(0.08 * dt);
            self.sparks.retain_mut(|s| {
                s.radius += s.speed * dt;
                s.life -= s.decay * dt;
                s.dir = rot * s.dir;
                s.life > 0.0
            });
        }
        self.pulse = (self.pulse - dt * 3.2).max(0.0);
        let (target, drag) = if playing { (40.0, 1.6) } else { (0.0, 0.9) };
        self.velocity += (target - self.velocity) * (dt * drag).min(1.0);
        self.spin = (self.spin + self.velocity * dt) % 360.0;
    }

    /// The record's angle in degrees: the Now Playing record and the sidebar's logo turn together.
    pub fn spin(&self) -> f32 {
        self.spin
    }

    /// Still turning: playing, or coasting to a stop after a pause.
    pub fn turning(&self) -> bool {
        self.velocity > 0.5
    }

    pub fn settling(&self) -> bool {
        self.energy > 0.002 || self.pulse > 0.0 || !self.sparks.is_empty() || self.velocity > 0.5
    }

    fn ring(&self, c: Pos2, radius: f32, outer: bool) -> Vec<Pos2> {
        let t = self.time;
        let (base, amp, rot, wob, src) = if outer {
            (1.08, 0.55, -t * 0.035, 2.0, &self.slow)
        } else {
            (1.045, 0.42, t * 0.05, 0.0, &self.level)
        };
        let rotation = Rot2::from_angle(rot);
        let (s_phi, c_phi) = (0.9 * t + wob).sin_cos();
        let (s_psi, c_psi) = (0.6 * t).sin_cos();
        let unit = &*UNIT128;
        let wobble_lut = &*WOBBLE128;
        let mirror = &*MIRRORED128;

        let knots: [Pos2; POINTS] = std::array::from_fn(|i| {
            let b = mirror[i];
            let v = 0.85 * src[b] + 0.15 * src[(b + 1).min(BANDS - 1)];
            let (s3, c3, s5, c5) = wobble_lut[i];
            let wobble = 0.012 * (s3 * c_phi + c3 * s_phi) + 0.008 * (s5 * c_psi - c5 * s_psi);
            c + rotation * unit[i] * (radius * (base * (1.0 + wobble) + amp * v))
        });
        // The cubic controls from the canvas path. Sample each short section as a single continuous stroke.
        const U1: f32 = 1.0 / 3.0;
        const U2: f32 = 2.0 / 3.0;
        const W1_A: f32 = 3.0 * (1.0 - U1) * (1.0 - U1) * U1;
        const W1_B: f32 = 3.0 * (1.0 - U1) * U1 * U1;
        const W1_Q: f32 = U1 * U1 * U1;
        const W2_A: f32 = 3.0 * (1.0 - U2) * (1.0 - U2) * U2;
        const W2_B: f32 = 3.0 * (1.0 - U2) * U2 * U2;
        const W2_Q: f32 = U2 * U2 * U2;

        let mut points = Vec::with_capacity(EDGE_LEN);
        for i in 0..POINTS {
            let p = knots[i];
            let q = knots[(i + 1) % POINTS];
            let da = (q - knots[(i + POINTS - 1) % POINTS]) * (1.0 / 6.0);
            let db = (q - p) - (knots[(i + 2) % POINTS] - p) * (1.0 / 6.0);
            let dq = q - p;
            points.push(p);
            points.push(p + da * W1_A + db * W1_B + dq * W1_Q);
            points.push(p + da * W2_A + db * W2_B + dq * W2_Q);
        }
        points
    }

    pub fn paint(&self, p: &Painter, c: Pos2, r: f32, texture: TextureId) {
        let unit = &*UNIT128;
        let glow = 0.06 + self.energy * 0.22 + self.pulse * 0.08;
        let glow_inner = self.tint.light(glow);
        let glow_outer = self.tint.light(0.0);
        let mut mesh = Mesh::default();
        mesh.reserve_vertices(POINTS * 2);
        let r_inner = r * 0.9;
        let r_outer = r * 1.9;
        for &v in unit {
            mesh.colored_vertex(c + v * r_inner, glow_inner);
            mesh.colored_vertex(c + v * r_outer, glow_outer);
        }
        mesh.indices.extend_from_slice(&GLOW_INDICES);
        p.add(Shape::mesh(mesh));

        p.add(Shape::closed_line(
            self.ring(c, r, true),
            (1.0, self.tint.light(0.22)),
        ));

        let edge = self.ring(c, r, false);
        let mut mesh = Mesh::default();
        mesh.reserve_vertices(EDGE_LEN * 7);
        let fill = self.tint.light(0.05 + self.energy * 0.08);
        let stops = [
            (-13.0, self.tint.light(0.0)),
            (-5.0, self.tint.light(0.032)),
            (0.0, self.tint.light(0.14)),
            (5.0, self.tint.light(0.032)),
            (13.0, self.tint.light(0.0)),
        ];
        let n = edge.len();
        for (i, &v) in edge.iter().enumerate() {
            let tangent = edge[(i + 1) % n] - edge[(i + n - 1) % n];
            let normal = vec2(tangent.y, -tangent.x).normalized();
            mesh.colored_vertex(c, fill);
            mesh.colored_vertex(v, fill);
            for (offset, color) in stops {
                mesh.colored_vertex(v + normal * offset, color);
            }
        }
        mesh.indices.extend_from_slice(&SPECTRUM_INDICES);
        p.add(Shape::mesh(mesh));

        p.add(Shape::closed_line(
            edge,
            (1.6, self.tint.light(0.55 + self.energy * 0.4)),
        ));

        // The ticks and sparks stay egui's own lines and circles: their soft edges keep the slowly turning ticks
        // from shimmering.
        let tick_rot = Rot2::from_angle(-self.time * 0.0175);
        let unit96 = &*UNIT96;
        let mirror96 = &*MIRRORED96;
        let major_color = self.tint.light(0.4);
        let base_r = 1.62 * r;
        for i in 0..TICKS {
            let v = self.level[mirror96[i]];
            let dir = tick_rot * unit96[i];
            let start = c + dir * base_r;
            let color = if i % 8 == 0 {
                major_color
            } else {
                self.tint.light(0.14 + v * 0.45)
            };
            p.line_segment(
                [start, start + dir * (r * (0.025 + v * 0.16))],
                (1.0, color),
            );
        }
        for s in &self.sparks {
            p.circle_filled(
                c + s.dir * (s.radius * r),
                s.size,
                self.tint.light(s.life * 0.8),
            );
        }

        self.disc(
            p,
            c,
            r * (1.0 + self.pulse * 0.022 + self.energy * 0.02),
            texture,
        );
    }

    fn disc(&self, p: &Painter, c: Pos2, r: f32, texture: TextureId) {
        let unit = &*UNIT128;
        // The sleeve casts a soft shadow across the luminous spectrum underneath it.
        let shadow_mesh = {
            let mut cache = self.shadow_cache.borrow_mut();
            if let Some((cc, cr, ref cached)) = *cache
                && cc == c
                && (cr - r).abs() < 0.05
            {
                Arc::clone(cached)
            } else {
                let mut shadow = Mesh::default();
                shadow.reserve_vertices(POINTS * 5);
                let shadow_center = c + vec2(0.0, r * 0.12);
                const STOPS: [(f32, Color32); 5] = [
                    (0.86, Color32::from_black_alpha(175)),
                    (1.02, Color32::from_black_alpha(130)),
                    (1.15, Color32::from_black_alpha(62)),
                    (1.32, Color32::from_black_alpha(13)),
                    (1.5, Color32::from_black_alpha(0)),
                ];
                for &v in unit {
                    for (radius, color) in STOPS {
                        shadow.colored_vertex(shadow_center + v * (r * radius), color);
                    }
                }
                shadow.indices.extend_from_slice(&SHADOW_INDICES);
                let arc = Arc::new(shadow);
                *cache = Some((c, r, Arc::clone(&arc)));
                arc
            }
        };
        p.add(Shape::Mesh(shadow_mesh));

        let rot = Rot2::from_angle(-self.spin.to_radians());
        let mut mesh = Mesh::with_texture(texture);
        mesh.reserve_vertices(1 + POINTS);
        let mid = pos2(0.5, 0.5);
        mesh.vertices.push(Vertex {
            pos: c,
            uv: mid,
            color: Color32::WHITE,
        });
        for &v in unit {
            mesh.vertices.push(Vertex {
                pos: c + v * r,
                uv: mid + rot * v * 0.5,
                color: Color32::WHITE,
            });
        }
        mesh.indices.extend_from_slice(&DISC_INDICES);
        p.add(Shape::mesh(mesh));

        p.circle_stroke(c, r, (1.0, self.tint.ink(0.24)));
        p.circle(
            c,
            r * 0.13,
            Color32::from_rgb(13, 13, 15),
            (1.2, self.tint.ink(0.4)),
        );
        p.circle_stroke(c, r * 0.117, (2.5, self.tint.ink(0.055)));
        p.circle_filled(c, r * 0.04, Color32::BLACK);
    }
}

fn mirrored(i: usize, count: usize) -> usize {
    i.min(count - i) * 2 * (BANDS - 1) / count
}
