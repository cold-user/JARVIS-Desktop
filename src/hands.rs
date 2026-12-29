use eframe::egui::{self, Color32, Painter, Pos2, Rect, Stroke, Vec2};
use std::time::{Duration, Instant};

#[derive(Default, Clone, Copy)]
struct Finger {
    armed: bool,
    frames: u8,
    down: bool,
    releasing: u8,
}
impl Finger {
    fn update(&mut self, ratio: f32, unique: bool) -> bool {
        if self.down {
            self.releasing = if ratio > 0.72 { self.releasing + 1 } else { 0 };
            if self.releasing < 2 {
                return false;
            }
            self.releasing = 0;
        }
        if ratio > 0.62 {
            self.armed = true;
            self.down = false;
        }
        if !self.armed || !unique || ratio >= 0.42 {
            self.frames = 0;
            return false;
        }
        self.frames += 1;
        if self.frames == 2 {
            self.armed = false;
            self.down = true;
            return true;
        }
        false
    }
}
#[derive(Default, Clone, Copy)]
struct Hand {
    contact: Option<(usize, Instant, Pos2, Vec2)>,
    resume: u8,
    fist: bool,
    fist_frames: u8,
    open_frames: u8,
    points: Option<[Pos2; 21]>,
    seen: Option<Instant>,
    fingers: [Finger; 4],
}
#[derive(Clone, Copy)]
pub struct Rotation(pub [f32; 4]);

impl Default for Rotation {
    fn default() -> Self {
        Self([0., 0., 0., 1.])
    }
}

impl Rotation {
    fn unit(q: [f32; 4]) -> Self {
        let length = q.iter().map(|x| x * x).sum::<f32>().sqrt();
        Self(q.map(|x| x / length))
    }

    // Apply each gesture in screen coordinates, even after a quarter turn.
    pub(crate) fn turn(&mut self, pitch: f32, yaw: f32, roll: f32) {
        let angle = (pitch * pitch + yaw * yaw + roll * roll).sqrt();
        if angle < 1e-7 {
            return;
        }
        let (s, w) = (angle * 0.5).sin_cos();
        let [x, y, z] = [pitch, yaw, roll].map(|v| v * s / angle);
        let [a, b, c, d] = self.0;
        *self = Self::unit([
            w * a + x * d + y * c - z * b,
            w * b + y * d + z * a - x * c,
            w * c + z * d + x * b - y * a,
            w * d - x * a - y * b - z * c,
        ]);
    }

    fn toward(self, goal: Self, amount: f32) -> Self {
        let dot = self.0.iter().zip(goal.0).map(|(a, b)| a * b).sum::<f32>();
        let sign = if dot < 0. { -1. } else { 1. };
        Self::unit(std::array::from_fn(|i| {
            self.0[i] * (1. - amount) + amount * goal.0[i] * sign
        }))
    }
}

#[derive(Default, Clone, Copy)]
pub struct Pose {
    pub rotation: Rotation,
    pub zoom: f32,
}
#[derive(Default)]
pub struct Hands {
    pub pointer: crate::pointer::Pointer,
    hands: [Hand; 2],
    pulses: [Option<(Pos2, Instant)>; 2],
    last: Option<Instant>,
    anchor: Option<(usize, Vec2)>,
    pair_gap: Option<Instant>,
    sound: Option<Instant>,
    release: [Option<(Instant, Pos2)>; 2],
    accepted: Option<Instant>,
    settling: Option<(usize, Instant)>,
    victory: Option<(usize, Instant, Pos2, u8)>,
    feedback: Option<(Instant, &'static str)>,
    pub pose: Pose,
    displayed: Pose,
    pub scroll_target: Option<&'static str>,
    pub scroll: f32,
}
impl Hands {
    pub fn sample(&self) -> Option<(Instant, usize, bool, bool, bool, bool, Option<Instant>)> {
        let t = self.last?;
        let mut current = self.hands.iter().filter(|h| h.seen == Some(t));
        Some((
            t,
            current.clone().count(),
            current.clone().any(|h| h.fist),
            current.any(|h| h.fingers[0].down),
            self.anchor.is_some_and(|a| a.0 == 2),
            self.victory.is_some_and(|v| v.3 >= 4),
            self.accepted,
        ))
    }
    pub fn display_pose(&mut self, dt: f32) -> Pose {
        let alpha = 1. - (-dt.clamp(0.001, 0.12) / 0.022).exp();
        self.displayed.rotation = self.displayed.rotation.toward(self.pose.rotation, alpha);
        self.displayed.zoom += (self.pose.zoom - self.displayed.zoom) * alpha;
        self.displayed
    }
    pub fn clear(&mut self) {
        self.pointer = Default::default();
        self.victory = None;
        self.hands = [Hand::default(); 2];
        self.pulses = [None; 2];
        self.settling = None;
        self.anchor = None;
        self.last = None;
        self.pair_gap = None;
        self.release = [None; 2];
        self.sound = None;
        self.feedback = None;
    }
    pub fn snap_sound(&mut self, age: f64) {
        if (0.0..0.25).contains(&age) {
            self.sound = Instant::now().checked_sub(Duration::from_secs_f64(age));
        }
    }
    pub fn feedback(&mut self, label: &'static str) {
        self.feedback = Some((Instant::now(), label));
    }
    pub fn confirm_selection(&mut self) -> bool {
        let tap = matches!(self.pointer.take(), Some(crate::pointer::Action::Click(_)));
        if self.confirm_snap() {
            return true;
        }
        if tap
            && let Some(t) = self.last
            && self
                .accepted
                .is_none_or(|a| t.saturating_duration_since(a) >= Duration::from_millis(380))
            && let Some((id, h)) = self
                .hands
                .iter()
                .enumerate()
                .find(|(_, h)| h.seen == Some(t))
            && let Some(points) = h.points
        {
            self.pulses[id] = Some((points[8], Instant::now()));
            self.accepted = Some(t);
            self.release = [None; 2];
            self.sound = None;
            return true;
        }
        false
    }
    fn confirm_snap(&mut self) -> bool {
        let Some(sound) = self.sound else {
            return false;
        };
        if sound.elapsed() > Duration::from_millis(280) || self.anchor.is_some_and(|a| a.0 == 2) {
            return false;
        }
        // Keep separate release candidates for both hands. Match the closest
        // motion timestamp.
        let matched = self
            .release
            .iter()
            .enumerate()
            .filter_map(|(i, release)| {
                let (at, cursor) = (*release)?;
                let difference = at.max(sound).duration_since(at.min(sound));
                if at.elapsed() > Duration::from_millis(240)
                    || difference > Duration::from_millis(155)
                {
                    return None;
                }
                Some((difference, i, at, cursor))
            })
            .min_by_key(|(difference, _, _, _)| *difference);
        let Some((_, i, at, cursor)) = matched else {
            return false;
        };
        if self.accepted.is_some_and(|last| {
            at.min(sound).saturating_duration_since(last) < Duration::from_millis(380)
        }) {
            self.release = [None; 2];
            self.sound = None;
            return false;
        }
        self.sound = None;
        self.release = [None; 2];
        let now = Instant::now();
        self.accepted = Some(at.max(sound));
        self.settling = Some((i, now));
        if self.anchor.is_some_and(|(id, _)| id == i) {
            self.anchor = None;
        }
        self.hands[i].fingers = [Finger::default(); 4];
        self.hands[i].fist_frames = 0;
        self.pulses[i] = Some((cursor, now));
        true
    }
    pub fn tick(&mut self) {
        self.scroll = 0.;
        if self
            .last
            .is_some_and(|t| t.elapsed() > Duration::from_millis(240))
        {
            self.clear();
        }
    }
    pub fn update(&mut self, screen: Rect, uv: Rect, raw: &[f32; 84], captured: Instant) {
        self.tick();
        if captured.elapsed() > Duration::from_millis(240) {
            self.clear();
            return;
        }
        if self.last.is_some_and(|last| captured < last) {
            return;
        }
        let previous = self.last.replace(captured);
        let mut grips = [None; 2];
        let mut victory = None;
        let mut visible = 0;
        let mut pointer = None;

        for (i, h) in self.hands.iter_mut().enumerate() {
            if h.seen.is_some_and(|last| {
                captured.saturating_duration_since(last) > Duration::from_millis(340)
            }) {
                *h = Hand::default();
            }
            let data = &raw[i * 42..i * 42 + 42];
            let pts: [Pos2; 21] = std::array::from_fn(|j| Pos2::new(data[j * 2], data[j * 2 + 1]));
            if pts[0] == Pos2::new(-1., -1.)
                || pts.iter().any(|p| {
                    !p.is_finite() || p.x < -0.15 || p.y < -0.15 || p.x > 1.15 || p.y > 1.15
                })
            {
                // Never act on stale points. Keep the pinch latch through a dropped frame.
                h.resume = 0;
                for finger in &mut h.fingers {
                    finger.frames = 0;
                }
                continue;
            }
            let mut p = pts.map(|pt| screen.min + (pt - uv.min) / uv.size() * screen.size());
            let width = p[5].distance(p[17]).max(0.86 * p[0].distance(p[9]));
            if width < screen.height() * 0.033 {
                h.resume = 0;
                for finger in &mut h.fingers {
                    finger.frames = 0;
                }
                continue;
            }
            visible += 1;
            // Do not match clicks across a sudden hand replacement.
            if h.points
                .is_some_and(|old| old[0].distance(p[0]) > screen.height() * 0.34)
            {
                *h = Hand::default();
                self.release[i] = None;
                self.anchor = None;
                self.victory = None;
            }
            // Detect contact before pointer smoothing, so a quick tap survives.
            let ratios = [8, 12, 16, 20].map(|j| p[4].distance(p[j]) / width);
            let extended =
                [8, 12, 16, 20].map(|j| p[j].distance(p[0]) > 1.06 * p[j - 2].distance(p[0]));
            let folded = [8, 12, 16, 20]
                .iter()
                .all(|&j| p[j].distance(p[0]) < 0.94 * p[j - 2].distance(p[0]));
            if !folded
                && screen.contains(p[8])
                && (0.0..=1.0).contains(&pts[8].x)
                && (0.0..=1.0).contains(&pts[8].y)
            {
                pointer = Some((i, pts[8], pts[5].lerp(pts[17], 0.5), ratios[0], extended[0]));
            }
            // Confirm a rapid thumb/fingertip separation against microphone timing.
            // Use the pre-release index position to avoid selection jitter.
            let nearest = (0..4)
                .min_by(|a, b| ratios[*a].total_cmp(&ratios[*b]))
                .unwrap();
            let separation = (p[8 + 4 * nearest] - p[4]) / width;
            if let Some((j, at, cursor, delta)) = h.contact {
                let elapsed = captured.saturating_duration_since(at);
                let current = (p[8 + 4 * j] - p[4]) / width;
                let quick = elapsed <= Duration::from_millis(125)
                    && (current - delta).length() > 0.38
                    && ratios[j] > 0.53;
                if elapsed > Duration::from_millis(125) || quick {
                    h.contact = None;
                    if quick
                        && !h.fist
                        && h.points
                            .is_some_and(|old| old[0].distance(p[0]) < width * 0.85)
                    {
                        self.release[i] = Some((captured, cursor));
                    }
                }
            }
            if ratios[nearest] < 0.48
                && !folded
                && !h.fist
                && screen.contains(p[8])
                && ratios
                    .iter()
                    .enumerate()
                    .all(|(k, r)| k == nearest || *r > ratios[nearest] + 0.07)
            {
                h.contact = Some((nearest, captured, p[8], separation));
            }
            let reacquired = h.seen.is_some()
                && (h.seen != previous
                    || h.seen.is_some_and(|t| {
                        captured.saturating_duration_since(t) > Duration::from_millis(115)
                    }));
            if let Some(old) = h.points {
                if !reacquired {
                    for j in 0..21 {
                        let movement = old[j].distance(p[j]) / width;
                        let gain = (0.14 + movement * 3.4).min(0.94);
                        p[j] = old[j].lerp(p[j], gain);
                    }
                }
            }
            h.points = Some(p);
            if reacquired
                && self.anchor.is_some_and(|(id, _)| id == i)
                && (h.seen.is_none_or(|t| {
                    captured.saturating_duration_since(t) > Duration::from_millis(115)
                }) || (h.fist && !folded)
                    || (!h.fist && ratios[0] > 0.72))
            {
                self.anchor = None;
            }
            h.seen = Some(captured);
            if self.settling.is_some_and(|(id, at)| {
                id == i && captured.saturating_duration_since(at) < Duration::from_millis(220)
            }) {
                h.fist = false;
                h.resume = 0;
                continue;
            }
            // Retain a confirmed V through mild foreshortening.
            let held = self
                .victory
                .is_some_and(|(id, _, _, count)| id == i && count >= 4);
            let straight = if held { 0.22 } else { 0.32 };
            let curl = if held { -0.03 } else { 0.08 };
            if [8, 12]
                .iter()
                .all(|&j| p[j].distance(p[0]) > p[j - 2].distance(p[0]) + straight * width)
                && [16, 20]
                    .iter()
                    .all(|&j| p[j].distance(p[0]) < p[j - 2].distance(p[0]) - curl * width)
                && p[8].distance(p[12]) > (if held { 0.32 } else { 0.42 }) * width
                && ratios[0].min(ratios[1]) > 0.8
                && screen.contains(p[9])
            {
                victory = Some((i, p[0].lerp(p[9], 0.65)));
            }
            let closed = folded && ratios[0] < 0.82;
            h.fist_frames = if closed {
                h.fist_frames.saturating_add(1)
            } else {
                0
            };
            h.open_frames = if !closed && extended.iter().any(|e| *e) {
                h.open_frames.saturating_add(1)
            } else {
                0
            };
            if h.fist_frames >= 3 && !h.fist {
                h.fist = true;
                h.fingers = [Finger::default(); 4];
                self.anchor = None;
            }
            if h.fist && h.open_frames >= 2 {
                h.fist = false;
                self.anchor = None;
            }
            if h.fist && h.open_frames > 0 {
                // Debounce release without rotating as the palm unfolds.
                continue;
            }
            if h.fist {
                grips[i] = Some(p[0].lerp(p[5].lerp(p[17], 0.5).lerp(p[9], 0.5), 0.65));
                continue;
            }
            h.fingers[0].update(
                ratios[0],
                nearest == 0
                    && !closed
                    && screen.contains(p[8])
                    && ratios[1..].iter().all(|r| *r > ratios[0] + 0.12),
            );
            // Reacquire a held pinch without synthesizing a click after tracking loss.
            let index = &mut h.fingers[0];
            // A pinch begun beyond the ultrawide crop must not click
            // as it moves back into view. It can still resume as a drag.
            if !screen.contains(p[8]) && ratios[0] < 0.42 {
                index.armed = false;
            }
            if !index.down
                && !index.armed
                && !closed
                && nearest == 0
                && ratios[0] < 0.39
                && ratios[1..].iter().all(|r| *r > ratios[0] + 0.12)
            {
                h.resume += 1;
                if h.resume >= 4 {
                    index.down = true;
                    self.anchor = None;
                }
            } else {
                h.resume = 0;
            }
            if h.fingers[0].down {
                grips[i] = Some(p[8]);
            }
        }
        self.pointer
            .update(captured, if visible == 1 { pointer } else { None });
        let prior = self.victory.take();
        if visible == 1
            && grips == [None, None]
            && let Some((id, center)) = victory
        {
            let mut next = (id, captured, center, 1);
            if let Some((hand, last, origin, count)) = prior
                && id == hand
                && captured > last
                && captured.duration_since(last) <= Duration::from_millis(100)
                && center.distance(origin) < screen.height() * 0.15
            {
                next.3 = count.saturating_add(1);
                if count >= 4 {
                    let movement = (center - origin) / screen.height();
                    let axis = if movement.x.abs() > movement.y.abs() {
                        Vec2::X
                    } else {
                        Vec2::Y
                    };
                    let d = movement.dot(axis);
                    let step = (d.abs() - 0.006).max(0.) * d.signum();
                    next.2 = center - axis * (d - step) * screen.height();
                    if axis == Vec2::Y {
                        self.pose.zoom = (self.pose.zoom - step * 2.5).clamp(-0.65, 0.68);
                    } else {
                        self.pose.rotation.turn(0., 0., -step * 4.);
                    }
                }
            }
            self.victory = Some(next);
        }
        // Bridge short single-hand gaps only with fresh measurements. Never
        // extrapolate through the gap or let a distant reappearance move the pose.
        if let Some((id, old)) = self.anchor
            && id < 2
            && grips[1 - id].is_none()
        {
            let h = &self.hands[id];
            if grips[id].is_none()
                && h.seen != self.last
                && h.seen.is_some_and(|t| {
                    captured.saturating_duration_since(t) <= Duration::from_millis(115)
                })
                && (h.fist || h.fingers[0].down)
            {
                return;
            }
            if grips[id].is_some_and(|pt| (pt.to_vec2() - old).length() > screen.height() * 0.19) {
                self.anchor = None;
            }
        }
        // Avoid accidental one-hand rotation when a two-hand pinch briefly drops.
        let interrupted_pair = self.anchor.is_some_and(|(id, _)| id == 2)
            && self
                .hands
                .iter()
                .any(|h| h.seen != self.last && (h.fist || h.fingers[0].down));
        if interrupted_pair {
            self.pair_gap.get_or_insert(previous.unwrap_or(captured));
            return;
        }
        let pair_gap = self.pair_gap.take();
        let mut grip = match grips {
            [Some(a), Some(b)] if a.distance(b) > 55.0 => Some((2, b - a)),
            [Some(a), None] => Some((0, a.to_vec2())),
            [None, Some(a)] => Some((1, a.to_vec2())),
            [Some(_), Some(_)] => {
                // Fingers overlapping cannot give a reliable twist.
                self.anchor = Some((2, Vec2::ZERO));
                return;
            }
            _ => None,
        };
        if matches!(grip, Some((2, _))) {
            self.release = [None; 2];
            for h in &mut self.hands {
                h.contact = None;
            }
        }
        if let (Some((id, old)), Some((next, new))) = (self.anchor, grip) {
            // Hold the anchor inside the noise floor. Slow deliberate motion accumulates.
            if id == next && (new - old).length() < screen.height() * 0.0025 {
                return;
            }
            if id == next && id == 2 && old.length() > 0. {
                let twist = (new.angle() - old.angle() + std::f32::consts::PI)
                    .rem_euclid(std::f32::consts::TAU)
                    - std::f32::consts::PI;
                let zoom = (new.length() / old.length()).ln();
                // A single bad landmark can temporarily double the span. Keep the
                // previous good pair for one frame, then re-anchor without a jump.
                if pair_gap.is_none() && (zoom.abs() > 0.42 || twist.abs() > 0.60) {
                    // Avoid blending the rejected coordinates into the next sample.
                    for hand in &mut self.hands {
                        hand.points = None;
                    }
                    self.pair_gap = Some(captured);
                    return;
                }
                let continuous = pair_gap.is_none_or(|last| {
                    captured.saturating_duration_since(last) <= Duration::from_millis(115)
                        && zoom.abs() < 0.18
                        && twist.abs() < 0.20
                });
                if continuous && twist.abs() < 0.65 {
                    // Accumulate small movements on each axis separately.
                    let twist = twist.signum() * (twist.abs() - 0.013).max(0.);
                    let zoom = zoom.signum() * (zoom.abs() - 0.014).max(0.);
                    grip = Some((
                        2,
                        Vec2::angled(old.angle() + twist) * (old.length() * zoom.exp()),
                    ));
                    if twist != 0. {
                        self.pose.rotation.turn(0., 0., -twist);
                    }
                    self.pose.zoom = (self.pose.zoom + zoom).clamp(-0.65, 0.68);
                }
            } else if id == next && id != 2 {
                let travel = new - old;
                let adjusted = travel * (1. - screen.height() * 0.0025 / travel.length());
                grip = Some((id, old + adjusted));
                let delta = adjusted / screen.height();
                if self.scroll_target.is_some() && !self.hands[id].fist {
                    self.scroll = adjusted.y * 1.6;
                } else {
                    self.pose.rotation.turn(delta.y * 5., delta.x * 6., 0.);
                }
            }
        }
        self.anchor = grip;
    }
    pub fn draw(&self, paint: &Painter, screen: Rect) {
        for (i, h) in self.hands.iter().enumerate() {
            if h.seen
                .is_some_and(|t| t.elapsed() > Duration::from_millis(100))
            {
                continue;
            }
            let Some(p) = h.points else { continue };
            if h.fist {
                let center = p[0].lerp(p[9], 0.65);
                paint.circle_filled(
                    center,
                    18.,
                    Color32::from_rgba_unmultiplied(35, 207, 250, 65),
                );
                paint.circle_stroke(center, 18., Stroke::new(2.0_f32, Color32::WHITE));
            }
            let hue = if i == 0 {
                Color32::from_rgb(74, 222, 255)
            } else {
                Color32::from_rgb(255, 182, 85)
            };
            for chain in [
                [0, 1, 2, 3, 4],
                [0, 5, 6, 7, 8],
                [5, 9, 10, 11, 12],
                [9, 13, 14, 15, 16],
                [13, 17, 18, 19, 20],
            ] {
                for edge in chain.windows(2) {
                    paint.line_segment(
                        [p[edge[0]], p[edge[1]]],
                        Stroke::new(1.4_f32, hue.gamma_multiply(0.72)),
                    );
                }
            }
            paint.line_segment([p[0], p[17]], Stroke::new(1.4_f32, hue));
            for (j, pt) in p.iter().enumerate() {
                if j > 0 && j % 4 == 0 {
                    paint.circle_filled(*pt, 9.0, hue.gamma_multiply(0.18));
                    paint.circle_stroke(*pt, 6.0, Stroke::new(1.5_f32, hue));
                }
                paint.circle_filled(*pt, 2.2, Color32::WHITE);
            }
            paint.circle_stroke(
                p[8],
                if h.fingers[0].down { 10.0 } else { 15.0 },
                Stroke::new(2.0_f32, hue),
            );
        }
        for &(at, started) in self.pulses.iter().flatten() {
            let t = started.elapsed().as_secs_f32() / 0.29;
            if t >= 1.0 {
                continue;
            }
            let fade = (1.0 - t).powi(2);
            let radius = 7.0 + 29.0 * (1.0 - fade);
            let light = Color32::from_rgb(89, 226, 255);
            paint.circle_filled(at, radius, light.gamma_multiply(0.22 * fade));
            paint.circle_stroke(
                at,
                radius,
                Stroke::new(1.0 + 2.0 * fade, light.gamma_multiply(fade)),
            );
            paint.circle_filled(at, 6.5 * fade, Color32::WHITE.gamma_multiply(fade));
            paint.ctx().request_repaint();
        }
        if let Some((t, label)) = self.feedback
            && t.elapsed() < Duration::from_millis(950)
        {
            paint.text(
                screen.center_bottom() - Vec2::Y * 176.,
                egui::Align2::CENTER_CENTER,
                label,
                egui::FontId::proportional(15.),
                Color32::WHITE,
            );
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    impl Pose {
        fn axis(self, index: usize) -> f32 {
            2. * self.rotation.0[index].atan2(self.rotation.0[3])
        }
    }

    #[test]
    fn screen_axes_and_display_follow_reversals() {
        let mut h = Hands::default();
        h.pose.rotation.turn(0., std::f32::consts::FRAC_PI_2, 0.);
        h.pose.rotation.turn(std::f32::consts::FRAC_PI_2, 0., 0.);
        // Pitch applied after a 90 degree yaw must rotate around screen X.
        for value in h.pose.rotation.0 {
            assert!((value - 0.5).abs() < 0.0001);
        }
        for _ in 0..10000 {
            h.pose.rotation.turn(0.01, -0.03, 0.02);
        }
        assert!((h.pose.rotation.0.iter().map(|x| x * x).sum::<f32>() - 1.).abs() < 1e-5);
        let mut h = Hands::default();
        h.pose.rotation.turn(0., 0.6, 0.);
        let first = h.display_pose(0.012).axis(1);
        assert!(first > 0.20 && first < 0.35);
        for _ in 0..5 {
            h.display_pose(0.012);
        }
        assert!(h.displayed.axis(1) > 0.57);
        h.pose.rotation.turn(0., -1.2, 0.);
        assert!(h.display_pose(0.012).axis(1) < 0.2);
        for _ in 0..6 {
            h.display_pose(0.012);
        }
        assert!(h.displayed.axis(1) < -0.55);
    }

    pub(crate) fn frame(grips: &[(usize, f32, f32, usize)]) -> [f32; 84] {
        let mut raw = [-1.; 84];
        for &(i, x, y, finger) in grips {
            let v = &mut raw[i * 42..i * 42 + 42];
            for pair in v.chunks_exact_mut(2) {
                pair.copy_from_slice(&[x, y]);
            }
            v[10] = x - 0.04;
            v[34] = x + 0.04;
            for (j, idx) in [8, 12, 16, 20].iter().enumerate() {
                v[idx * 2] = x + j as f32 * 0.045;
            }
            v[8] = if finger < 4 {
                x + finger as f32 * 0.045
            } else {
                x - 0.09
            };
        }
        raw
    }
    fn send(h: &mut Hands, raw: [f32; 84], delay: u64) {
        h.update(
            Rect::from_min_size(Pos2::ZERO, Vec2::splat(900.)),
            Rect::from_min_max(Pos2::ZERO, Pos2::new(1., 1.)),
            &raw,
            Instant::now() - Duration::from_millis(delay),
        );
    }
    #[test]
    fn tap_toggles_once_even_if_snap_audio_arrives_late() {
        for i in [0, 1] {
            let mut h = Hands::default();
            for (ms, f) in [(200, 4), (170, 4), (140, 4), (100, 0), (65, 0), (25, 4)] {
                let mut raw = frame(&[(i, 0.5, 0.5, f)]);
                raw[i * 42 + 17] = 0.42;
                raw[i * 42 + 9] = 0.42;
                send(&mut h, raw, ms);
                assert_eq!(h.confirm_selection(), ms == 25);
            }
            h.snap_sound(0.02);
            assert!(!h.confirm_selection());
        }
    }
    #[test]
    fn victory_requires_hold_and_reanchors_after_loss() {
        let mut h = Hands::default();
        let pose = |x, y| {
            let mut raw = frame(&[(0, x, y, 4)]);
            for (j, dx, dy) in [
                (9, 0., 0.1),
                (6, -0.03, 0.15),
                (10, 0.03, 0.15),
                (8, -0.06, 0.24),
                (12, 0.06, 0.24),
                (14, 0., 0.12),
                (18, 0., 0.12),
                (16, 0., 0.06),
                (20, 0., 0.06),
            ] {
                raw[j * 2] = x + dx;
                raw[j * 2 + 1] = y - dy;
            }
            raw
        };
        for t in (1..=4).rev() {
            send(&mut h, pose(0.5, 0.6), t * 30 + 90);
        }
        assert_eq!(h.pose.zoom, 0.);
        send(&mut h, pose(0.5, 0.54), 90);
        assert!(h.pose.zoom > 0.08);
        send(&mut h, pose(0.57, 0.54), 60);
        assert!(h.pose.axis(2).abs() > 0.05);
        let zoom = h.pose.zoom;
        send(&mut h, [-1.; 84], 30);
        send(&mut h, pose(0.57, 0.46), 0);
        assert_eq!(zoom, h.pose.zoom);
        assert!(!h.confirm_selection());
    }
    #[test]
    fn cooldown_does_not_queue_a_second_click() {
        let mut h = Hands::default();
        let dock = Pos2::new(450., 450.);
        let now = Instant::now();
        h.accepted = Some(now - Duration::from_millis(410));
        // A second release and sound occurred 300 ms after the first click.
        // The UI thread processes the pair once the cooldown has already elapsed.
        h.release[0] = Some((now - Duration::from_millis(110), dock));
        h.snap_sound(0.10);
        assert!(!h.confirm_snap());
        assert!(!h.confirm_selection() && h.pulses == [None, None]);
        h.release[0] = Some((now, dock));
        assert!(!h.confirm_snap());
        h.snap_sound(0.);
        assert!(h.confirm_snap());
    }

    #[test]
    fn snap_requires_both_signals_and_fires_once() {
        for i in 0..2 {
            for j in 0..4 {
                for audio_first in [true, false] {
                    let mut h = Hands::default();
                    let shut = frame(&[(i, 0.5, 0.5, j)]);
                    let open = frame(&[(i, 0.5, 0.5, 4)]);
                    send(&mut h, open, 140);
                    send(&mut h, shut, 90);
                    send(&mut h, shut, 60);
                    assert!(!h.confirm_selection());
                    if audio_first {
                        h.snap_sound(0.06);
                    }
                    assert!(!h.confirm_snap());
                    send(&mut h, open, 30);
                    if !audio_first {
                        assert!(!h.confirm_snap());
                        h.snap_sound(0.02);
                    }
                    assert!(h.confirm_snap());
                    assert!(h.pulses[i].is_some());
                    assert!(!h.confirm_snap());
                    send(&mut h, open, 0);
                    assert!(!h.confirm_selection());
                }
            }
        }
    }
    #[test]
    fn snap_draws_expanding_ring_at_cursor_then_fades() {
        let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(3440., 1440.));
        let ctx = egui::Context::default();
        let mut h = Hands::default();
        let at = Pos2::new(1789., 1381.);
        let mut render = |age_ms| {
            let input = egui::RawInput {
                screen_rect: Some(screen),
                ..Default::default()
            };
            let out = ctx.run_ui(input, |ui| {
                h.pulses[0] = Some((at, Instant::now() - Duration::from_millis(age_ms)));
                h.draw(ui.painter(), screen);
            });
            let ring = out.shapes.iter().find_map(|s| {
                if let egui::Shape::Circle(c) = &s.shape {
                    if c.stroke.width > 0. {
                        assert_eq!(c.center, at);
                        assert!(s.clip_rect.contains(at + Vec2::Y * c.radius));
                        return Some((c.radius, c.stroke.color.a()));
                    }
                }
                None
            });
            if ring.is_some() {
                let meshes = ctx.tessellate(out.shapes, out.pixels_per_point);
                assert!(meshes.iter().any(|mesh| {
                    match &mesh.primitive {
                        egui::epaint::Primitive::Mesh(m) => m
                            .vertices
                            .iter()
                            .any(|v| v.pos.distance(at) < 8. && v.color.a() > 0),
                        _ => false,
                    }
                }));
            }
            ring
        };
        let first = render(0).unwrap();
        let middle = render(145).unwrap();
        assert!(first.0 < middle.0 && first.1 > middle.1);
        assert!(render(300).is_none());
    }
    #[test]
    fn two_hand_audio_match_uses_closest_release() {
        let dock = Pos2::new(450., 720.);
        for i in 0..2 {
            let mut h = Hands::default();
            let now = Instant::now();
            let chat = dock + Vec2::X * 96.;
            let other = dock - Vec2::X * 96.;
            h.release[i] = Some((now - Duration::from_millis(50), chat));
            h.release[1 - i] = Some((now - Duration::from_millis(120), other));
            h.snap_sound(0.055);
            assert!(h.confirm_snap());
            assert!(h.pulses[i].unwrap().0 == chat);
            assert!(h.pulses[i].is_some() && h.pulses[1 - i].is_none());
            assert!(!h.confirm_snap());
        }
    }

    #[test]
    fn silent_pinch_and_unrelated_sound_do_not_click() {
        let mut h = Hands::default();
        send(&mut h, frame(&[(0, 0.5, 0.5, 1)]), 80);
        send(&mut h, frame(&[(0, 0.5, 0.5, 4)]), 20);
        assert!(!h.confirm_snap());
        h.snap_sound(0.23);
        assert!(!h.confirm_snap());
        h.clear();
        h.snap_sound(0.01);
        send(&mut h, frame(&[(0, 0.5, 0.5, 1)]), 150);
        send(&mut h, frame(&[(0, 0.5, 0.5, 4)]), 0);
        assert!(!h.confirm_snap());
        assert!(!h.confirm_selection());
    }
    #[test]
    #[ignore = "Requires MediaPipe public test fixtures from external fixture directory"]
    fn replay_public_hand_poses() {
        let dir = std::path::PathBuf::from(std::env::var_os("FIXTURES").unwrap());
        let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(3440., 1440.));
        let uv = Rect::from_center_size(
            Pos2::new(0.5, 0.5),
            Vec2::new(1., (16. / 9.) / screen.aspect_ratio()),
        );
        for name in [
            "fist",
            "pointing_up",
            "thumb_up",
            "right_hands",
            "fist-stress",
            "pointing_up-stress",
            "right_hands-stress",
        ] {
            let mut h = Hands::default();
            h.scroll_target = Some("Terminal");
            let raw = std::fs::read(dir.join(format!("{name}.frames"))).unwrap();
            let mut engaged = 0;
            let mut clicks = 0;
            assert_eq!(raw.len(), 60 * 336);
            for frame in raw.chunks_exact(336) {
                let points = std::array::from_fn(|i| {
                    f32::from_le_bytes(frame[i * 4..i * 4 + 4].try_into().unwrap())
                });
                h.update(screen, uv, &points, Instant::now());
                if h.anchor.is_some() {
                    engaged += 1;
                }
                if h.confirm_selection() {
                    clicks += 1;
                }
            }
            println!(
                "{name}: {engaged} grip frames, {clicks} clicks, yaw {}",
                h.pose.axis(1)
            );
            assert_eq!(clicks, 0);
            if name == "fist" {
                assert!(engaged >= 55 && h.pose.axis(1) > 4.);
            } else if name == "fist-stress" {
                assert!(engaged >= 47 && h.pose.axis(1).is_finite() && h.pose.axis(1).abs() > 0.01);
            } else {
                assert_eq!(engaged, 0);
            }
        }
    }
    #[test]
    fn held_pinch_resumes_after_timeout_without_click_or_jump() {
        let mut h = Hands::default();
        send(&mut h, frame(&[(0, 0.3, 0.4, 4)]), 0);
        for _ in 0..2 {
            send(&mut h, frame(&[(0, 0.3, 0.4, 0)]), 0);
        }
        assert!(!h.confirm_selection() && h.hands[0].fingers[0].down);
        send(&mut h, frame(&[]), 360);
        for _ in 0..5 {
            send(&mut h, frame(&[(1, 0.65, 0.4, 0)]), 0);
            assert!(!h.confirm_selection());
            assert_eq!(h.pose.axis(1), 0.);
        }
        send(&mut h, frame(&[(1, 0.71, 0.4, 0)]), 0);
        assert!(h.pose.axis(1) > 0.25);
        send(&mut h, frame(&[(1, 0.71, 0.4, 4)]), 0);
        for _ in 0..2 {
            send(&mut h, frame(&[(1, 0.73, 0.4, 0)]), 0);
        }
        assert!(!h.confirm_selection() && h.hands[1].fingers[0].down);
    }
    #[test]
    fn rotation_survives_noisy_release_and_chat_drag_scrolls() {
        let mut h = Hands::default();
        send(&mut h, frame(&[(0, 0.4, 0.3, 4)]), 0);
        for _ in 0..2 {
            send(&mut h, frame(&[(0, 0.4, 0.3, 0)]), 0);
        }
        let mut noisy = frame(&[(0, 0.4, 0.41, 0)]);
        noisy[8] -= 0.065;
        send(&mut h, noisy, 0);
        assert!(h.hands[0].fingers[0].down);
        for y in [0.5, 0.62, 0.74, 0.85] {
            send(&mut h, frame(&[(0, 0.4, y, 0)]), 0);
        }
        assert!(h.pose.axis(0) > 1.55);
        let pitch = h.pose.axis(0);
        h.scroll_target = Some("Chat");
        send(&mut h, frame(&[(0, 0.4, 0.74, 0)]), 0);
        assert!(h.scroll < 0.);
        assert_eq!(h.pose.axis(0), pitch);
        h.tick();
        assert_eq!(h.scroll, 0.);
    }
    #[test]
    fn missing_hand_during_zoom_never_turns_into_a_drag() {
        let mut h = Hands::default();
        send(&mut h, frame(&[(0, 0.3, 0.5, 4), (1, 0.7, 0.5, 4)]), 120);
        for ms in [90, 60] {
            send(&mut h, frame(&[(0, 0.3, 0.5, 0), (1, 0.7, 0.5, 0)]), ms);
        }
        for x in [0.34, 0.42] {
            send(&mut h, frame(&[(0, x, 0.5, 0)]), 30);
        }
        send(&mut h, frame(&[(0, 0.42, 0.5, 0), (1, 0.67, 0.5, 0)]), 0);
        assert_eq!(h.pose.axis(1), 0.);
        assert_eq!(h.pose.zoom, 0.);
        assert!(!h.confirm_selection());
    }
    #[test]
    fn pair_reanchors_after_long_gap_and_close_contact() {
        let mut h = Hands::default();
        send(&mut h, frame(&[(0, 0.3, 0.5, 4), (1, 0.7, 0.5, 4)]), 230);
        for ms in [215, 200] {
            send(&mut h, frame(&[(0, 0.3, 0.5, 0), (1, 0.7, 0.5, 0)]), ms);
        }
        send(&mut h, frame(&[]), 150);
        send(&mut h, frame(&[(0, 0.3, 0.5, 0), (1, 0.73, 0.47, 0)]), 40);
        assert_eq!(h.pose.zoom, 0.);
        assert_eq!(h.pose.rotation.0, Rotation::default().0);
        let mut h = Hands::default();
        send(&mut h, frame(&[(0, 0.48, 0.5, 4), (1, 0.52, 0.5, 4)]), 80);
        for ms in [60, 40] {
            send(&mut h, frame(&[(0, 0.48, 0.5, 0), (1, 0.52, 0.5, 0)]), ms);
        }
        assert!(!h.confirm_selection() && h.pulses == [None, None]);
        send(&mut h, frame(&[(0, 0.35, 0.5, 0), (1, 0.65, 0.5, 0)]), 0);
        assert_eq!(h.pose.zoom, 0.);
        assert_eq!(h.pose.rotation.0, Rotation::default().0);
    }
    #[test]
    fn spreading_with_small_vertical_noise_does_not_roll() {
        let mut h = Hands::default();
        send(&mut h, frame(&[(0, 0.3, 0.5, 4), (1, 0.7, 0.5, 4)]), 200);
        for ms in [170, 140] {
            send(&mut h, frame(&[(0, 0.3, 0.5, 0), (1, 0.7, 0.5, 0)]), ms);
        }
        for i in 1..=4 {
            send(
                &mut h,
                frame(&[(0, 0.3, 0.5, 0), (1, 0.7 + i as f32 * 0.03, 0.505, 0)]),
                140 - i * 30,
            );
        }
        assert!(h.pose.zoom > 0.20);
        assert_eq!(h.pose.axis(2), 0.);
    }
    #[test]
    fn single_bad_span_does_not_zoom_or_reverse() {
        let mut h = Hands::default();
        send(&mut h, frame(&[(0, 0.4, 0.5, 4), (1, 0.6, 0.5, 4)]), 210);
        for ms in [180, 150] {
            send(&mut h, frame(&[(0, 0.4, 0.5, 0), (1, 0.6, 0.5, 0)]), ms);
        }
        send(&mut h, frame(&[(0, 0.4, 0.5, 0), (1, 0.82, 0.5, 0)]), 120);
        assert_eq!(h.pose.zoom, 0.);
        send(&mut h, frame(&[(0, 0.4, 0.5, 0), (1, 0.6, 0.5, 0)]), 90);
        assert!(h.pose.zoom.abs() < 0.01);
        send(&mut h, frame(&[(0, 0.4, 0.5, 0), (1, 0.63, 0.5, 0)]), 60);
        assert!(h.pose.zoom > 0.06);
    }
    #[test]
    fn alternating_loss_still_zooms_and_twists() {
        let mut h = Hands::default();
        send(&mut h, frame(&[(0, 0.3, 0.5, 4), (1, 0.7, 0.5, 4)]), 230);
        for ms in [215, 200] {
            send(&mut h, frame(&[(0, 0.3, 0.5, 0), (1, 0.7, 0.5, 0)]), ms);
        }
        for i in 1..=4 {
            let before = (h.pose.zoom, h.pose.rotation.0);
            send(&mut h, frame(&[(0, 0.3, 0.5, 0)]), 200 - 40 * i + 20);
            assert_eq!(before, (h.pose.zoom, h.pose.rotation.0));
            let d = i as f32 * 0.02;
            send(
                &mut h,
                frame(&[(0, 0.3, 0.5, 0), (1, 0.7 + d, 0.5 - d, 0)]),
                200 - 40 * i,
            );
            assert!(!h.confirm_selection());
            assert_eq!(h.pose.axis(1), 0.);
        }
        println!("zoom {:.3} twist {:.3}", h.pose.zoom, h.pose.axis(2));
        assert!(h.pose.zoom > 0.18 && h.pose.axis(2) > 0.15);
    }

    #[test]
    fn intermittent_tracking_keeps_slow_drag_and_rejects_jumps() {
        let mut h = Hands::default();
        send(&mut h, frame(&[(0, 0.3, 0.4, 4)]), 230);
        for ms in [215, 200] {
            send(&mut h, frame(&[(0, 0.3, 0.4, 0)]), ms);
        }
        for i in 1..=4 {
            let before = h.pose.rotation.0;
            send(&mut h, frame(&[]), 200 - 40 * i + 20);
            assert_eq!(h.pose.rotation.0, before);
            assert!(!h.confirm_selection());
            send(
                &mut h,
                frame(&[(0, 0.3 + i as f32 * 0.015, 0.4, 0)]),
                200 - 40 * i,
            );
            assert!(!h.confirm_selection());
        }
        let angle = h.pose.axis(1);
        println!("intermittent drag {angle:.3} of 0.360 rad");
        assert!(angle > 0.29 && angle <= 0.36);
        send(&mut h, frame(&[]), 20);
        send(&mut h, frame(&[(0, 0.60, 0.4, 0)]), 0);
        assert_eq!(h.pose.axis(1), angle);
    }

    #[test]
    fn steady_hold_then_sweep() {
        let mut h = Hands::default();
        send(&mut h, frame(&[(0, 0.4, 0.5, 4)]), 0);
        for _ in 0..4 {
            send(&mut h, frame(&[(0, 0.4, 0.5, 0)]), 0);
        }
        let mut peak = 0.0_f32;
        for i in 0..90 {
            let jitter = ((i * 47 % 17) as f32 - 8.) * 0.00055;
            send(&mut h, frame(&[(0, 0.4 + jitter, 0.5, 0)]), 0);
            peak = peak.max(h.pose.axis(1).abs().to_degrees());
        }
        for i in 1..=12 {
            send(&mut h, frame(&[(0, 0.4 + i as f32 * 0.02, 0.5, 0)]), 0);
        }
        println!(
            "hold peak {peak:.3} deg; sweep {:.3} of 1.44 radians",
            h.pose.axis(1)
        );
        assert!(h.pose.axis(1) > 1.35);
        assert!(peak < 0.25);
    }
    #[test]
    fn pinch_entering_from_below_dock_does_not_click() {
        let mut h = Hands::default();
        send(&mut h, frame(&[(0, 0.5, 0.91, 4)]), 0);
        for y in [1.08, 1.04, 0.98, 0.97, 0.94, 0.88] {
            send(&mut h, frame(&[(0, 0.5, y, 0)]), 0);
            assert!(!h.confirm_selection() && h.pulses[0].is_none());
        }
        assert!(h.pose.axis(0) < -0.1);
    }
    #[test]
    fn drag_then_spread_and_twist() {
        let mut h = Hands::default();
        send(&mut h, frame(&[(0, 0.25, 0.45, 4), (1, 0.65, 0.45, 4)]), 0);
        for _ in 0..6 {
            send(&mut h, frame(&[(0, 0.25, 0.45, 0), (1, 0.65, 0.45, 4)]), 0);
        }
        send(&mut h, frame(&[(0, 0.32, 0.53, 0), (1, 0.65, 0.45, 4)]), 0);
        assert!(h.pose.axis(1) > 0.0 && h.pose.axis(0) > 0.0);
        for _ in 0..6 {
            send(&mut h, frame(&[(0, 0.32, 0.53, 0), (1, 0.65, 0.45, 0)]), 0);
        }
        send(&mut h, frame(&[(0, 0.25, 0.58, 0), (1, 0.72, 0.35, 0)]), 0);
        assert!(h.pose.zoom > 0.0 && h.pose.axis(2) > 0.0);
        assert!(!h.confirm_selection());
    }
}
