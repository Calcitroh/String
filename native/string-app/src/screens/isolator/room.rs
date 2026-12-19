//! The stage uses one pinhole camera. Only the light and sound sculptures move.
use super::*;
use egui::{Mesh, Painter, Shape};
use std::f32::consts::TAU;
fn light(a: f32) -> Color32 {
    let v = a.clamp(0., 255.) as u8;
    Color32::from_rgb_additive(v, v, v.saturating_add(v / 28))
}
fn line(p: &Painter, a: Pos2, b: Pos2, w: f32, k: f32) {
    p.line_segment([a, b], Stroke::new(w, light(k)));
}
fn neon(p: &Painter, a: Pos2, b: Pos2, w: f32, k: f32) {
    for (size, l) in [(14., 0.038), (7., 0.08), (3., 0.19), (1., 1.)] {
        line(p, a, b, w * size, k * l);
    }
}
fn fade(p: &Painter, q: [Pos2; 4], a: f32, b: f32) {
    let mut m = Mesh::default();
    m.reserve_vertices(4);
    m.reserve_triangles(2);
    for (x, v) in q.into_iter().zip([a, a, b, b]) {
        m.colored_vertex(x, light(v));
    }
    m.add_triangle(0, 1, 2);
    m.add_triangle(2, 3, 0);
    p.add(Shape::mesh(m));
}
fn haze(p: &Painter, c: Pos2, rx: f32, ry: f32, power: f32) {
    let mut m = Mesh::default();
    m.reserve_vertices(42);
    m.reserve_triangles(40);
    m.colored_vertex(
        c,
        if power < 0. {
            Color32::from_black_alpha((-power) as u8)
        } else {
            light(power)
        },
    );
    for n in 0..=40 {
        let t = n as f32 * TAU / 40.;
        m.colored_vertex(c + vec2(t.cos() * rx, t.sin() * ry), Color32::TRANSPARENT);
        if n > 0 {
            m.add_triangle(0, n, n + 1);
        }
    }
    p.add(Shape::mesh(m));
}
pub(super) fn paint(
    ui: &mut Ui,
    r: Rect,
    levels: [f32; 6],
    c: &Controls,
    time: f32,
    ready: bool,
) -> Option<usize> {
    let p = &ui.painter().with_clip_rect(ui.clip_rect().intersect(r));
    p.rect_filled(r, 0., Color32::from_rgb(3, 3, 5));
    let (w, h) = (r.width(), r.height());
    let mouse = ui.ctx().pointer_hover_pos().filter(|&x| r.contains(x));
    let shift = mouse.map_or(0., |x| (x.x - r.center().x) / w);
    let dx = ui
        .ctx()
        .animate_value_with_time(ui.scope_id().with("stage-camera"), shift, 0.28);
    let v = pos2(r.center().x + dx * w * 0.038, r.top() + 0.407 * h);
    let at = |x: f32, y: f32, z: f32| v + vec2((x - dx * 0.038) * 0.5 * w / z, -y * 0.42 * h / z);
    haze(p, v, w * 0.57, h * 0.54, 28.);
    let size = h.min(w * 0.42);
    let center = v - vec2(0., size * 0.104);
    let radius = size * 0.12;
    haze(p, center, radius * 2.4, radius * 2.4, 45.);
    for side in [-1., 1.] {
        // Luminous fins, vanishing rails and raked overhead trusses.
        for n in (0..11).rev() {
            let z = 1.12 * 1.32_f32.powi(n);
            let q = |x, y| at(side * x, y, z);
            let a = q(1.14, -1.);
            let b = q(0.83, 0.43);
            let d = q(0.25, 1.32);
            let k = 1. / z.powf(0.86);
            line(p, a, b, 17. * k, 14. * k);
            line(p, b, d, 17. * k, 14. * k);
            line(p, a, b, 1., 60. * k);
            neon(p, b, d, 1.6 * k, 190. * k);
            neon(p, q(1.064, -0.65), q(0.89, 0.16), 1.35 * k, 157. * k);
            line(p, q(0.95, -1.), q(1.1, 0.7), 1., 29.);
            line(p, q(0.88, 0.44), q(0.97, 0.44), 2., 130. * k);
        }
        for x in [0.42, 0.68, 0.72, 1.14] {
            neon(
                p,
                at(side * x, 1., 0.85),
                at(side * x, 1., 7.),
                1.,
                if x == 0.68 { 145. } else { 33. },
            );
        }
        for n in 0..13 {
            let x = side * (0.13 * n as f32 + 0.065);
            line(p, at(x, -1., 0.66), at(x, -1., 12.), 1., 14.);
        }
        for x in [0.041, 0.501, 1.01] {
            neon(
                p,
                at(side * x, -1., 0.68),
                at(side * x, -1., 9.),
                1.,
                if x > 1. { 110. } else { 46. },
            );
        }
    }
    for n in 0..24 {
        let z = 0.72 + n as f32 * 0.32;
        line(p, at(-2., -1., z), at(2., -1., z), 1., 21. / z);
    }
    for n in 1..=190 {
        let x = ((n * 431) % 197) as f32 / 197.;
        let y = ((n * 59) % 191) as f32 / 191.;
        p.circle_filled(
            r.min + vec2(x * w, y * h * 0.61),
            0.48 + 0.39 * (n % 3) as f32,
            light(20. + (n % 7) as f32 * 8.),
        );
    }
    haze(p, v + vec2(0., 0.079 * h), 0.46 * w, 0.075 * h, 42.);
    for i in 0..4 {
        let d = radius * (1. + i as f32 * 0.125);
        p.circle_stroke(
            center,
            d,
            Stroke::new(1., light(if i == 0 { 150. } else { 24. })),
        );
    }
    p.circle_filled(center, radius - 1., Color32::from_gray(6));
    p.circle_stroke(center, radius, Stroke::new(5., light(22.)));
    let peak = levels.into_iter().fold(0., f32::max);
    for j in 0..3 {
        let mut wave = Vec::new();
        for n in 0..=48 {
            let x = n as f32 / 24. - 1.;
            let y = (x * 5.8 + time * 1.4 + j as f32 * 0.77).sin()
                * (1. - x * x)
                * (0.19 + 0.18 * peak);
            wave.push(center + vec2(x * radius * 0.76, y * radius));
        }
        p.add(Shape::line(
            wave,
            Stroke::new(1.35, light(192. - j as f32 * 51.)),
        ));
    }
    let mut click = None;
    let cell = w / 6.;
    for (j, i) in ORDER.into_iter().enumerate() {
        let x = r.left() + (j as f32 + 0.5) * cell;
        let z = 1.31 - (j as f32 - 2.5).abs() * 0.066;
        let sx = 2. * z * (x - v.x) / w + dx * 0.038;
        let base = at(sx, -1., z);
        let hot = Rect::from_center_size(pos2(x, r.top() + h * 0.59), vec2(cell * 0.97, h * 0.64));
        let response = widgets::hit(ui, hot, ("stem-object", i), NAMES[i]).on_hover_text(format!(
            "{} · {}",
            NAMES[i],
            if ready {
                "Click to solo or release"
            } else {
                "Choose a solo for the split"
            }
        ));
        if response.clicked() {
            click = Some(i);
        }
        let hover = ui
            .ctx()
            .animate_bool_with_time(response.id, response.hovered(), 0.14);
        let audible = c.heard(i) && c.gain[i] > 0.;
        let level = levels[i];
        let strength = if audible { 0.82 + 0.18 * level } else { 0.16 };
        let bright = strength + 0.32 * hover + if c.solo[i] { 0.26 } else { 0. };
        let half = cell * 0.324;
        let lamp = base - vec2(0., h * 0.244);
        let upper = pos2(x + (v.x - x) * 0.115, r.top());
        fade(
            p,
            [
                upper - vec2(half * 0.35, 0.),
                upper + vec2(half * 0.35, 0.),
                base + vec2(half, 0.),
                base - vec2(half, 0.),
            ],
            0.,
            bright * 20.,
        );
        haze(p, lamp, half * 1.24, h * 0.39, bright * 26.);
        // Faceted platforms, with reflected light on the floor.
        let edge = |d: f32, y: f32| -> Vec<Pos2> {
            (0..8)
                .map(|k| {
                    let a = (k as f32 + 0.5) * TAU / 8.;
                    at(sx + d * a.cos() * z / 9., -1. + y, z + d * a.sin() * 0.123)
                })
                .collect()
        };
        let rim = edge(1., 0.045);
        let bottom = edge(1., -0.048);
        for k in [0, 1, 2, 3, 7] {
            let n = (k + 1) % 8;
            let a = bottom[k];
            let b = bottom[n];
            fade(
                p,
                [a, b, b + (b - v) * 0.53, a + (a - v) * 0.53],
                30. * bright,
                0.,
            );
            p.add(Shape::convex_polygon(
                vec![rim[k], rim[n], b, a],
                Color32::from_gray(9),
                Stroke::new(1., light(36.)),
            ));
            neon(p, a, b, 1., bright * 126.);
        }
        p.add(Shape::convex_polygon(
            rim.clone(),
            Color32::from_gray(14),
            Stroke::new(1.1, light(151. * bright)),
        ));
        p.add(Shape::closed_line(
            edge(0.76, 0.05),
            Stroke::new(1., light(68. * bright)),
        ));
        haze(
            p,
            base - vec2(0., h * 0.023),
            half * 0.94,
            h * 0.052,
            bright * 91.,
        );
        // Project a suspended, twisting ribbon of illuminated sound. Each source
        // has a different harmonic pattern, driven by that source's stereo level.
        let u = half.min(h * 0.206);
        // Dark falloff behind the foreground sources keeps the rails in the distance.
        haze(p, lamp, u * 1.51, u * 1.33, -178.);
        let phase = time * 0.88 + i as f32 * 1.18;
        let dy = 0.012 * h * phase.sin() + hover * 0.029 * h;
        let mut spine = Vec::with_capacity(27);
        for k in 0..27 {
            let t = (k as f32 - 13.) / 13.;
            let angle = t * 3.45 + phase;
            let envelope = (1. - t * t).max(0.).sqrt();
            let wave = (angle * (i as f32 * 0.26 + 1.41)).cos();
            let amp = (0.24 + 0.22 * wave + level * 0.36) * envelope;
            let d = 1. + 0.15 * angle.cos();
            let mid = lamp + vec2(u * t * 0.94 / d, u * 0.205 * angle.sin() - dy);
            let a = mid - vec2(0., 1. + amp * u / d);
            let b = mid + vec2(0., 1. + amp * u / d);
            line(p, a, b, (u * 0.095).max(2.), bright * 24.);
            line(
                p,
                a,
                b,
                (u * 0.039).clamp(1., 2.5),
                bright * (192. + wave * 48.),
            );
            spine.push(a);
            let reflected = pos2(mid.x, base.y + h * 0.137 + u * 0.08 * wave);
            line(
                p,
                reflected,
                reflected + vec2(t * 2., u * amp * 0.8),
                1.2,
                bright * 28.,
            );
        }
        p.add(Shape::line(spine, Stroke::new(0.7, light(bright * 65.))));
        if c.solo[i] || hover > 0.05 {
            neon(
                p,
                base + vec2(-half * 0.61, h * 0.096),
                base + vec2(half * 0.61, h * 0.096),
                1.5,
                if c.solo[i] { 230. } else { hover * 155. },
            );
        }
    }
    fade(
        p,
        [
            r.left_top(),
            r.right_top(),
            r.right_bottom(),
            r.left_bottom(),
        ],
        0.,
        1.,
    );
    p.rect_stroke(
        r,
        0.,
        Stroke::new(1., Color32::from_gray(37)),
        StrokeKind::Inside,
    );
    click
}
