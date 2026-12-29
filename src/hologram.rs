use std::{collections::VecDeque, f32::consts::TAU};

use eframe::egui::{self, Color32, Painter, Pos2, Rect, Shape, Stroke, Vec2};

pub const WAVE_POINTS: usize = 144;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scan_surface_is_visible_and_rotates() {
        let ctx = egui::Context::default();
        let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(3440., 1440.));
        let stage = Rect::from_center_size(screen.center(), Vec2::splat(1000.));
        let mut points = vec![[300., 200., 5.]; 478];
        points[10] = [300., 100., 15.];
        points[152] = [300., 300., 15.];
        points[1] = [300., 200., -50.];
        let draw = |age| {
            let result = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(screen),
                    ..Default::default()
                },
                |ui| {
                    scan_surface(ui, stage, &points, age);
                },
            );
            let surface = result
                .shapes
                .iter()
                .find_map(|s| match &s.shape {
                    Shape::Mesh(mesh) if mesh.vertices.len() == 478 => Some(mesh),
                    _ => None,
                })
                .unwrap();
            assert!(surface.is_valid());

            assert_eq!(surface.indices.len(), 852 * 3);
            assert!(
                surface
                    .vertices
                    .iter()
                    .all(|v| stage.contains(v.pos) && v.color.a() > 0)
            );
            surface.vertices[1].pos.x
        };
        assert!((draw(0.8) - draw(2.4)).abs() > 40.);
    }
}

fn scan_surface(ui: &egui::Ui, stage: Rect, points: &[[f32; 3]], age: f32) {
    if points.len() != 478 || !points.iter().flatten().all(|n| n.is_finite()) {
        return;
    }
    let c = stage.center();
    let p = ui.painter();
    let radius = (stage.width() * 0.19).clamp(65., 200.);
    let origin = points[168];
    let height = (points[152][1] - points[10][1]).abs().max(1.);
    let yaw = (age * 1.96).sin() * 0.39;
    let beam = (age * 2.15).cos();
    let fade = 1.0;
    let cyan = Color32::from_rgb(90, 229, 255);
    p.circle_filled(
        c,
        radius * 1.12,
        Color32::from_black_alpha((196. * fade) as u8),
    );
    p.circle_stroke(
        c,
        radius * 1.12,
        Stroke::new(1.0_f32, cyan.gamma_multiply(fade * 0.52)),
    );
    let nodes: Vec<_> = points
        .iter()
        .map(|pt| {
            let x = (pt[0] - origin[0]) / height;
            let z = (pt[2] - origin[2]) / height;
            let y = (pt[1] - (points[152][1] + points[10][1]) * 0.5) / height;
            let perspective = 1. / (1. + 0.34 * (z * yaw.cos() - x * yaw.sin()));
            c + Vec2::new(x * yaw.cos() + z * yaw.sin(), y) * radius * 1.78 * perspective
        })
        .collect();
    let mut surface = egui::Mesh::default();
    for (i, &at) in nodes.iter().enumerate() {
        let depth = (origin[2] - points[i][2]) / height;
        let bright =
            (0.45 + depth * 1.35 + (origin[0] - points[i][0]) / height * 0.22).clamp(0.1, 0.95);
        surface.colored_vertex(at, Color32::from_rgb(50, 193, 221).gamma_multiply(bright));
    }
    for tri in include_bytes!("face_triangles.bin").chunks_exact(6) {
        let id = |i: usize| u16::from_le_bytes([tri[i], tri[i + 1]]) as u32;
        surface.add_triangle(id(0), id(2), id(4));
    }
    p.add(Shape::mesh(surface));
    for edge in include_bytes!("face_edges.bin").chunks_exact(4) {
        let a = nodes[u16::from_le_bytes([edge[0], edge[1]]) as usize];
        let b = nodes[u16::from_le_bytes([edge[2], edge[3]]) as usize];
        let light = (1. - ((a.y - c.y) / radius - beam).abs() * 6.).max(0.);
        p.line_segment(
            [a, b],
            Stroke::new(
                0.68 + light,
                cyan.gamma_multiply((0.095 + 0.82 * light) * fade),
            ),
        );
    }
    for at in nodes {
        p.circle_filled(at, 0.85, Color32::WHITE.gamma_multiply(fade * 0.42));
    }
    p.hline(
        c.x - radius * 0.77..=c.x + radius * 0.77,
        c.y + radius * beam,
        Stroke::new(2.0_f32, cyan.gamma_multiply(fade)),
    );
    ui.ctx().request_repaint();
}

/// Procedural guide only. No camera pixels are shown before verification.
pub fn face_scan(ui: &egui::Ui, stage: Rect, enrolling: bool, mesh: Option<&[[f32; 3]]>) {
    let p = ui.painter();
    let c = stage.center();
    let t = ui.input(|i| i.time) as f32;
    let r = (stage.width() * 0.22).clamp(72., 234.);
    let cyan = Color32::from_rgb(74, 217, 255);
    let beam = (t * 2.85).sin() * 0.79;
    for i in 0..180 {
        let angle = TAU * i as f32 / 180.;
        let axis = Vec2::angled(angle);
        let bright = (angle - t * 1.65).cos().max(0.).powi(10);
        let length = if i % 15 == 0 { 0.061 } else { 0.018 };
        p.line_segment(
            [c + axis * r, c + axis * r * (1. + length)],
            Stroke::new(1.5_f32, cyan.gamma_multiply(0.25 + bright * 0.75)),
        );
    }
    for j in 0..4 {
        let base = TAU * j as f32 / 4. + t * 0.31;
        p.add(Shape::line(
            (0..36)
                .map(|i| c + Vec2::angled(base + i as f32 * 0.03) * r * 0.94)
                .collect(),
            Stroke::new(1.7_f32, cyan.gamma_multiply(0.66)),
        ));
    }
    if let Some(points) = mesh {
        scan_surface(ui, stage, points, t);
    } else {
        for (width, alpha) in [(12., 0.055), (4., 0.2), (1.2, 0.85)] {
            let half = r * (0.78 - beam * beam).sqrt();
            p.hline(
                c.x - half..=c.x + half,
                c.y + beam * r,
                Stroke::new(width as f32, cyan.gamma_multiply(alpha)),
            );
        }
    }
    p.text(
        c - Vec2::Y * (r * 1.12 + 16.),
        egui::Align2::CENTER_CENTER,
        "J A R V I S    /    F A C E   I D",
        egui::FontId::monospace(15.),
        cyan,
    );
    p.text(
        c + Vec2::Y * (r * 1.12 + 15.),
        egui::Align2::CENTER_CENTER,
        if enrolling {
            "Enrolling  ·  Hold still"
        } else {
            "Verifying locally  ·  Look at the camera"
        },
        egui::FontId::proportional(18.),
        Color32::WHITE,
    );
    ui.ctx().request_repaint();
}

pub fn waveform(paint: &Painter, rect: Rect, peaks: &VecDeque<(f32, f32)>, fade: f32, mic: bool) {
    let mid = rect.center().y;
    paint.hline(
        rect.x_range(),
        mid,
        Stroke::new(0.7_f32, Color32::from_rgb(25, 54, 68)),
    );
    if fade <= 0.0 || peaks.is_empty() {
        return;
    }
    let maximum = peaks.iter().fold(
        if mic { 0.025_f32 } else { 0.16_f32 },
        |max, &(low, high)| max.max(low.abs()).max(high.abs()),
    );
    let gain = rect.height() / (2.1 * maximum);
    let step = rect.width() / (WAVE_POINTS - 1) as f32;
    let tint = if mic { (85, 218, 228) } else { (105, 179, 255) };
    for (index, &(low, high)) in peaks.iter().enumerate() {
        let age = (peaks.len() - 1 - index) as f32;
        let x = rect.right() - age * step;
        let alpha = (fade * (1.0 - 0.74 * age / WAVE_POINTS as f32) * 225.0) as u8;
        let color = Color32::from_rgba_unmultiplied(tint.0, tint.1, tint.2, alpha);
        paint.line_segment(
            [
                Pos2::new(x, mid - high * gain),
                Pos2::new(x, mid - low * gain),
            ],
            Stroke::new((step * 0.55).clamp(1.0, 1.8), color),
        );
    }
}

pub fn stage(ui: &egui::Ui, rect: Rect, working: bool, audio: f32) {
    let paint = ui.painter().with_clip_rect(rect);
    let time = ui.input(|input| input.time) as f32;
    let center = rect.center();
    let radius = (rect.width() * 0.40).min(rect.height() * 0.31);
    let cyan = |alpha| Color32::from_rgba_unmultiplied(44, 197, 250, alpha);
    for band in (1..=16).rev() {
        paint.circle_filled(center, radius * (0.25 + 0.075 * band as f32), cyan(3));
    }

    let floor = center + Vec2::Y * radius * 0.90;
    for band in (1..=24).rev() {
        let size = radius * (0.32 + band as f32 * 0.012);
        let shadow = (0..=72)
            .map(|i| {
                let (y, x) = (TAU * i as f32 / 72.0).sin_cos();
                floor + Vec2::new(x, y * 0.22) * size
            })
            .collect();
        paint.add(Shape::convex_polygon(
            shadow,
            Color32::from_black_alpha(7),
            Stroke::NONE,
        ));
    }
    for ring in [0.44, 0.70, 0.91, 1.15] {
        let points = (0..=96)
            .map(|i| {
                let (y, x) = (TAU * i as f32 / 96.0).sin_cos();
                floor + Vec2::new(x, y * 0.21) * (radius * ring)
            })
            .collect();
        paint.add(Shape::line(points, Stroke::new(1.0_f32, cyan(60))));
    }
    for x in -5..=5 {
        let x = x as f32;
        paint.line_segment(
            [
                floor + Vec2::new(x * radius * 0.115, -radius * 0.20),
                floor + Vec2::new(x * radius * 0.23, radius * 0.40),
            ],
            Stroke::new(0.7_f32, cyan(25)),
        );
    }

    for i in 0..180 {
        let angle = TAU * i as f32 / 180.0 + time * 0.033;
        let (y, x) = angle.sin_cos();
        let axis = Vec2::new(x, y) * radius;
        let length = if i % 15 == 0 { 0.054 } else { 0.014 };
        paint.line_segment(
            [center + axis * 1.04, center + axis * (1.04 + length)],
            Stroke::new(1.25_f32, cyan(if i % 15 == 0 { 218 } else { 90 })),
        );
    }
    let tilt = (time * 0.34).sin() * if working { 0.33 } else { 0.18 };
    for (ring, speed, segments) in [(0.96, 0.22, 6), (0.84, -0.31, 4), (0.72, 0.14, 3)] {
        for segment in 0..segments {
            let start = time * speed + TAU * segment as f32 / segments as f32;
            let color = if segments == 4 {
                Color32::from_rgb(245, 153, 77)
            } else {
                cyan((155.0 + audio * 95.0) as u8)
            };
            let points = (0..=24)
                .map(|i| {
                    let angle = start + TAU * 0.76 * i as f32 / (24 * segments) as f32;
                    let (y, x) = angle.sin_cos();
                    let perspective = 1.0 / (1.0 - x * tilt * 0.4);
                    center
                        + Vec2::new(x * (0.85 + tilt), y + x * tilt * 0.44)
                            * (radius * ring * perspective)
                })
                .collect();
            paint.add(Shape::line(points, Stroke::new(1.5_f32, color)));
        }
    }

    let sweep = (0.5 + 0.5 * (time * if working { 2.8 } else { 1.1 }).sin()) * 1.35 - 0.675;
    let travel = center + Vec2::Y * (sweep * radius);
    paint.line_segment(
        [
            travel - Vec2::X * radius * 0.61,
            travel + Vec2::X * radius * 0.61,
        ],
        Stroke::new(1.0_f32, cyan((45.0 + audio * 115.0) as u8)),
    );
    for (i, factor) in [-1.0, 1.0].into_iter().enumerate() {
        let edge = center + Vec2::X * factor * radius * 1.02;
        for j in 0..7 {
            let lug = edge + Vec2::Y * (j as f32 - 3.0) * radius * 0.14;
            let length = if j % 3 == 0 { 14.0 } else { 7.0 };
            let alpha = if ((time * 3.0) as usize + i) % 7 == j {
                190
            } else {
                70
            };
            paint.line_segment(
                [lug, lug + Vec2::X * factor * length],
                Stroke::new(1.0_f32, cyan(alpha)),
            );
        }
    }
}
