use crate::hands::Hands;
use eframe::egui::{self, Color32, Rect, TextureHandle, TextureOptions, Vec2};
use std::{
    io,
    path::PathBuf,
    sync::atomic::{AtomicBool, Ordering},
    sync::mpsc::{self, Receiver, TryRecvError},
    sync::{Arc, Mutex},
    thread,
    time::{Duration, Instant},
};
const WIDTH: usize = 960;
const HEIGHT: usize = 540;
struct Frame {
    time: Instant,
    state: u8,
    landmarks: [f32; 84],
    mesh: Option<Vec<[f32; 3]>>,
    bytes: Vec<u8>,
}
#[derive(Default)]
struct MouseReport {
    next: Option<Instant>,
    frame: Option<Instant>,
    frames: u32,
    single: u32,
    moves: u32,
    clicks: u32,
    scrolls: u32,
    blocked: u32,
}
impl MouseReport {
    // Replace a single local counter snapshot. Never store landmarks or cursor locations.
    fn report(&mut self, state: &str) {
        if state == "active" && self.next.is_some_and(|t| t > Instant::now()) {
            return;
        }
        self.next = Some(Instant::now() + Duration::from_secs(2));
        let _ = std::fs::write(
            crate::desktop::view_request_path().with_file_name("hand-mouse-status.txt"),
            format!(
                "{state} frames={} single={} moves={} clicks={} scrolls={} blocked={}",
                self.frames, self.single, self.moves, self.clicks, self.scrolls, self.blocked
            ),
        );
    }
}

#[derive(Default)]
struct Glide {
    from: Option<egui::Pos2>,
    goal: Option<(Instant, egui::Pos2)>,
}
impl Glide {
    fn step(&mut self, now: Instant) -> Option<egui::Pos2> {
        let (start, end) = self.goal?;
        let fraction = (now.saturating_duration_since(start).as_secs_f32() / 0.024).min(1.);
        if fraction >= 1. {
            self.goal = None;
        }
        Some(self.from.unwrap_or(end).lerp(end, fraction))
    }
}
struct MouseSession {
    glide: Glide,
    sent: Option<egui::Pos2>,
    hands: Hands,
    stats: MouseReport,
    until: Instant,
    heartbeat: Instant,
    last: Instant,
    enabled: bool,
    announced: bool,
}
impl MouseSession {
    fn process(&mut self, time: Instant, landmarks: &[f32; 84]) {
        if Instant::now() >= self.until || time.elapsed() > Duration::from_millis(180) {
            self.glide.goal = None;
            self.hands.clear();
            return;
        }
        self.last = Instant::now();
        let screen = Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(WIDTH as f32, HEIGHT as f32));
        let uv = Rect::from_min_size(egui::Pos2::ZERO, Vec2::splat(1.));
        self.hands.update(screen, uv, landmarks, time);
        let stats = &mut self.stats;
        if let Some((t, count, ..)) = self.hands.sample()
            && stats.frame != Some(t)
        {
            stats.frame = Some(t);
            stats.frames += 1;
            stats.single += u32::from(count == 1);
        }
        stats.report("active");
        if !self.enabled || self.heartbeat.elapsed() > Duration::from_secs(1) {
            self.hands.pointer = Default::default();
            return;
        }
        use crate::pointer::Action;
        let action = self.hands.pointer.take();
        self.glide.goal = None;
        match action {
            Some(Action::Move(pos)) => {
                self.glide.from = self.sent.filter(|last| last.distance(pos) < 0.22);
                self.glide.goal = Some((Instant::now(), pos));
                self.advance();
            }
            Some(Action::Click(_)) => {
                if let Some(p) = self.sent {
                    if crate::pointer::apply(Action::Click(p)) {
                        stats.clicks += 1;
                    } else {
                        stats.blocked += 1;
                    }
                }
            }
            Some(Action::Wheel(n)) => {
                if crate::pointer::apply(Action::Wheel(n)) {
                    stats.scrolls += 1;
                } else {
                    stats.blocked += 1;
                }
            }
            None => {}
        }
    }
    fn advance(&mut self) {
        if !self.enabled
            || self.heartbeat.elapsed() > Duration::from_secs(1)
            || Instant::now() >= self.until
            || self.last.elapsed() > Duration::from_millis(65)
        {
            self.glide.goal = None;
            return;
        }
        if let Some(p) = self.glide.step(Instant::now())
            && Some(p) != self.sent
        {
            if crate::pointer::apply(crate::pointer::Action::Move(p)) {
                self.sent = Some(p);
                self.stats.moves += 1;
            } else {
                self.stats.blocked += 1;
                self.sent = None;
                self.glide.goal = None;
            }
        }
    }
}

pub struct Camera {
    mouse: Arc<Mutex<Option<MouseSession>>>,
    pub hands: Hands,
    stop: Arc<AtomicBool>,
    frames: Receiver<Frame>,
    texture: Option<TextureHandle>,
    pub live: bool,
    pub enrolling: bool,
    last: Instant,
    seen: bool,
    pub matched: Option<Instant>,

    pub mesh: Option<Vec<[f32; 3]>>,
}
impl Camera {
    pub fn start(enroll: bool, repaint: egui::Context) -> io::Result<Self> {
        let local = PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap_or_default());
        let root = local.join("JARVIS Desktop Beta/Hands");
        if root.join("owner.dpapi").exists() == enroll {
            return Err(io::Error::other(if enroll {
                "A reference already exists. I won't replace it."
            } else {
                "Say Jarvis, remember my face first, Sir."
            }));
        }
        let folder = crate::folder();
        let index = std::fs::read_to_string(folder.join("camera.txt"))
            .unwrap_or_default()
            .trim()
            .parse::<usize>()
            .unwrap_or(0);
        let rate = match crate::edition() {
            "Lite" => 20,
            "Pro" => 60,
            _ => 30,
        };
        let mouse = Arc::new(Mutex::new(None::<MouseSession>));
        let tracking = mouse.clone();
        let stop = Arc::new(AtomicBool::new(false));
        let capture_stop = stop.clone();
        let detect_stop = stop.clone();
        let latest: crate::capture::Latest = Default::default();
        let pending = latest.clone();
        let (tx, rx) = mpsc::sync_channel(1);
        let (sender, frames) = mpsc::sync_channel(1);
        thread::spawn(move || {
            let _ = crate::capture::run(index, rate, capture_stop, latest, tx);
        });
        thread::spawn(move || {
            let run = || -> Result<(), Box<dyn std::error::Error>> {
                let mut gate = Some(crate::face::Gate::new(
                    &folder,
                    root.join("owner.dpapi"),
                    enroll,
                )?);
                let mut hand = None;
                let mut slots = crate::landmarks::Slots::default();
                let start = Instant::now();
                let mut stamp = 0i64;
                while rx.recv().is_ok() && !detect_stop.load(Ordering::Acquire) {
                    let Some((time, bytes)) = pending.lock().unwrap().take() else {
                        continue;
                    };
                    if time.elapsed() > Duration::from_millis(115) {
                        continue;
                    }
                    stamp =
                        (time.saturating_duration_since(start).as_millis() as i64).max(stamp + 1);
                    let (state, mesh) = if let Some(g) = gate.as_mut() {
                        g.check(&bytes, stamp)?
                    } else {
                        (1, None)
                    };
                    if detect_stop.load(Ordering::Acquire) {
                        break;
                    }
                    let mut landmarks = [-1.; 84];
                    let verified = matches!(state, 1 | 2);
                    if verified {
                        if gate.take().is_some() {
                            hand = Some(crate::landmarks::Tracker::new(&folder, false)?);
                        }
                        landmarks = slots.update(
                            &hand.as_mut().unwrap().run(&bytes, WIDTH, HEIGHT, stamp)?,
                            stamp,
                        );
                    }
                    if let Some(session) = tracking.lock().unwrap().as_mut() {
                        if !verified {
                            break;
                        }
                        session.process(time, &landmarks);
                        continue;
                    }
                    if sender
                        .send(Frame {
                            time,
                            state,
                            landmarks,
                            mesh,
                            bytes: if verified { bytes } else { vec![] },
                        })
                        .is_err()
                    {
                        break;
                    }
                    repaint.request_repaint();
                    if state > 2 && state != 9 {
                        break;
                    }
                }
                Ok(())
            };
            unsafe {
                use windows::Win32::System::WinRT::*;
                if RoInitialize(RO_INIT_MULTITHREADED).is_ok() {
                    let _ = run();
                    RoUninitialize();
                }
            }
            detect_stop.store(true, Ordering::Release);
            repaint.request_repaint();
        });
        Ok(Self {
            mouse,
            hands: Hands::default(),
            stop,
            frames,
            texture: None,
            live: false,
            enrolling: enroll,
            last: Instant::now(),
            seen: false,
            matched: None,
            mesh: None,
        })
    }
    pub fn start_mouse(&mut self, until: Instant) {
        assert!(self.live && self.matched.is_some());
        self.hands.clear();
        self.texture = None;
        let now = Instant::now();
        *self.mouse.lock().unwrap() = Some(MouseSession {
            glide: Default::default(),
            sent: None,
            hands: Default::default(),
            stats: Default::default(),
            until,
            heartbeat: now,
            last: now,
            enabled: false,
            announced: false,
        });
        // Interpolate movement only. Clicks and scrolls always require new sensor data.
        let mouse = self.mouse.clone();
        thread::spawn(move || {
            loop {
                thread::sleep(Duration::from_millis(8));
                let mut guard = mouse.lock().unwrap();
                let Some(session) = guard.as_mut() else {
                    break;
                };
                if session.until != until || Instant::now() >= until {
                    break;
                }
                session.advance();
            }
        });
        // Unblock a preview frame already in flight.
        while self.frames.try_recv().is_ok() {}
    }
    // None indicates failure. True is emitted once, after receiving fresh landmarks.
    pub fn mouse_heartbeat(&self, enable: bool) -> Option<bool> {
        let mut guard = self.mouse.lock().unwrap();
        let session = guard.as_mut()?;
        session.heartbeat = Instant::now();
        if session.last.elapsed() >= Duration::from_secs(3) {
            return None;
        }
        session.enabled = enable;
        if !enable {
            session.glide.goal = None;
            session.sent = None;
            session.hands.pointer = Default::default();
        }
        let ready = enable
            && !session.announced
            && session.stats.frames > 0
            && session.last.elapsed() < Duration::from_millis(180);
        session.announced |= ready;
        Some(ready)
    }
    pub fn stop_mouse(&mut self) {
        if let Some(mut session) = self.mouse.lock().unwrap().take() {
            session.stats.report("off");
            self.hands.clear();
            self.last = Instant::now();
            self.live = false;
        }
    }
    pub fn paint(
        &mut self,
        ui: &egui::Ui,
        rect: Rect,
    ) -> Result<Option<&'static str>, &'static str> {
        self.hands.tick();
        let aspect = rect.aspect_ratio() * HEIGHT as f32 / WIDTH as f32;
        let size = Vec2::new(aspect.min(1.0), aspect.recip().min(1.0));
        let uv = Rect::from_center_size(egui::pos2(0.5, 0.5), size);
        let mut message = None;
        match self.frames.try_recv() {
            Ok(f) => {
                self.seen = true;
                self.last = Instant::now();
                match f.state {
                    0 | 9 => {
                        if f.state == 9 {
                            self.mesh = f.mesh;
                        }
                        self.live = false;
                        self.hands.clear();
                        self.texture = None;
                    }
                    1 | 2 => {
                        self.mesh = None;
                        if f.state == 2 {
                            self.enrolling = false;
                            message = Some(
                                "Your face reference is encrypted on this PC, Sir. Hand controls are on.",
                            );
                        }
                        self.live = f.time.elapsed() < Duration::from_millis(300);
                        if self.live {
                            self.matched.get_or_insert_with(Instant::now);
                            self.hands.update(rect, uv, &f.landmarks, f.time);
                            let image = egui::ColorImage::from_rgb([WIDTH, HEIGHT], &f.bytes);
                            if let Some(texture) = self.texture.as_mut() {
                                texture.set(image, TextureOptions::LINEAR);
                            } else {
                                self.texture = Some(ui.ctx().load_texture(
                                    "camera",
                                    image,
                                    TextureOptions::LINEAR,
                                ));
                            }
                        } else {
                            self.hands.clear();
                        }
                    }
                    3 => return Err("Please start the camera with only your face in view, Sir."),
                    4 => return Err("The face didn't match. I stopped the camera, Sir."),
                    5 => return Err("I couldn't get a clear face. Camera off, Sir."),
                    6 => return Err("Please remember your face first."),
                    7 => return Err("A reference already exists. Camera off."),
                    _ => return Err("Face check failed. Camera off."),
                }
            }
            Err(TryRecvError::Disconnected) => {
                return Err("Camera or face check unavailable. Camera off.");
            }
            Err(TryRecvError::Empty) => {}
        }
        if self.last.elapsed() > Duration::from_secs(if self.seen { 3 } else { 15 }) {
            return Err("Camera stopped responding. Camera off.");
        }
        if self.last.elapsed() > Duration::from_millis(300) {
            self.live = false;
            self.hands.clear();
        }
        if self.live {
            if let Some(t) = &self.texture {
                ui.painter()
                    .image(t.id(), rect, uv, Color32::from_rgb(157, 181, 203));
            }
        }
        Ok(message)
    }
}
impl Drop for Camera {
    fn drop(&mut self) {
        self.stop_mouse();
        self.stop.store(true, Ordering::Release);
    }
}

#[cfg(test)]
impl Camera {
    pub fn simulated() -> Self {
        Self {
            mouse: Default::default(),
            hands: Hands::default(),
            stop: Arc::new(AtomicBool::new(false)),
            frames: mpsc::channel().1,
            texture: None,
            live: true,
            enrolling: false,
            last: Instant::now(),
            seen: true,
            matched: Some(Instant::now()),
            mesh: None,
        }
    }
}

#[test]
fn cursor_glide_reaches_target_without_overshoot() {
    let t = Instant::now();
    let mut g = Glide {
        from: Some(egui::pos2(0., 0.)),
        goal: Some((t, egui::pos2(0.9, 0.6))),
    };
    for i in 1..=3 {
        let p = g.step(t + Duration::from_millis(i * 8)).unwrap();
        assert!((p.x - i as f32 * 0.3).abs() < 0.0001);
    }
    assert!(g.step(t + Duration::from_millis(32)).is_none());
}
