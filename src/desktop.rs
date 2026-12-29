use std::{
    collections::VecDeque,
    env, io,
    path::PathBuf,
    time::{Duration, Instant},
};

use eframe::egui::{self, Color32, Pos2, Sense, Shape, Stroke, Vec2, ViewportCommand};
use global_hotkey::{
    GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState,
    hotkey::{Code, HotKey, Modifiers},
};
use serde_json::{Value, json};
use tray_icon::{
    Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent,
    menu::{Menu, MenuEvent, MenuItem},
};

use crate::{hologram, reactor::Reactor, service::Service};

const CARD: Color32 = Color32::from_rgb(18, 18, 18);
const WHITE: Color32 = Color32::WHITE;
const MAX_REPLY_BYTES: usize = 256 * 1024;
pub struct Arguments {
    pub offline: bool,
}

impl Arguments {
    pub fn parse() -> io::Result<Self> {
        let mut args = Self { offline: false };
        let mut input = env::args_os().skip(1);
        while let Some(flag) = input.next() {
            match flag.to_str() {
                Some("--compact" | "--larp") => {}
                Some("--preview") => args.offline = true,

                _ => return Err(io::Error::other("Unknown JARVIS command-line option")),
            }
        }
        Ok(args)
    }
}

pub fn view_request_path() -> PathBuf {
    PathBuf::from(env::var_os("LOCALAPPDATA").unwrap_or_default())
        .join("JARVIS Desktop Beta/view-request")
}

#[derive(Clone, Copy)]
enum Control {
    Send,
    Stop,
    Mic,
}

fn control(ui: &mut egui::Ui, icon: Control, label: &str, active: bool) -> egui::Response {
    let response = ui
        .add_sized([32.0, 32.0], egui::Button::new("").frame(false))
        .on_hover_text(label);
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Button, ui.is_enabled(), label)
    });
    let center = response.rect.center();
    let highlighted = response.hovered() || response.has_focus() || active;
    let hover = ui
        .ctx()
        .animate_bool_with_time(response.id.with("hover"), highlighted, 0.16);
    if hover > 0.0 {
        let alpha = |maximum: f32| (maximum * hover).round() as u8;
        let radius = 13.0 + 2.0 * hover;
        ui.painter().circle_filled(
            center,
            radius + 1.0,
            Color32::from_rgba_unmultiplied(57, 161, 206, alpha(18.0)),
        );
        ui.painter().circle_filled(
            center,
            radius,
            Color32::from_rgba_unmultiplied(29, 49, 64, alpha(235.0)),
        );
        ui.painter().circle_stroke(
            center,
            radius - 0.5,
            Stroke::new(
                1.0_f32,
                Color32::from_rgba_unmultiplied(99, 197, 237, alpha(75.0)),
            ),
        );
    }
    if response.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    let ink = if highlighted {
        Color32::from_rgb(171, 230, 255)
    } else {
        WHITE
    };
    let stroke = Stroke::new(1.5_f32, ink);
    let point = |[x, y]: [f32; 2]| center + Vec2::new(x, y);
    let line = |points: &[[f32; 2]]| {
        ui.painter().add(Shape::line(
            points.iter().copied().map(point).collect(),
            stroke,
        ));
    };
    match icon {
        Control::Send => {
            line(&[[-5.0, -1.0], [0.0, -6.0], [5.0, -1.0]]);
            line(&[[0.0, -6.0], [0.0, 7.0]]);
        }
        Control::Stop => {
            ui.painter().rect_filled(
                egui::Rect::from_center_size(center, Vec2::splat(9.0)),
                2,
                ink,
            );
        }
        Control::Mic => {
            ui.painter().rect_stroke(
                egui::Rect::from_center_size(center - Vec2::Y * 2.0, Vec2::new(6.0, 10.0)),
                3,
                stroke,
                egui::StrokeKind::Inside,
            );
            line(&[
                [-5.5, 0.0],
                [-5.0, 4.0],
                [-2.5, 6.0],
                [2.5, 6.0],
                [5.0, 4.0],
                [5.5, 0.0],
            ]);
            line(&[[0.0, 6.0], [0.0, 9.0]]);
        }
    }
    response
}

const CUES: [&str; 3] = [
    "Show both open hands beside your face. Keep them in view.",
    "Both hands detected. Pinch both thumbs and index fingers. Spread slowly, then bring them together.",
    "Lower one hand. After I stop speaking, snap three times, two seconds apart.",
];
#[derive(Default)]
struct Guide {
    started: bool,
    step: Option<usize>,
    pair_frames: u32,
    zoom_frames: u32,
    snap_start: Option<u64>,
    prompted: bool,
    sec: u64,
    last: Option<Instant>,
    snap: Option<Instant>,
    counts: [u32; 10],
    pose: crate::hands::Pose,
    report: String,
}
struct Tray {
    _icon: TrayIcon,
    show: MenuItem,
    wake: MenuItem,
    exit: MenuItem,
    setup: MenuItem,
    install_update: MenuItem,
}

impl Tray {
    fn new() -> Result<Self, Box<dyn std::error::Error>> {
        let menu = Menu::new();
        let show = MenuItem::new("Open JARVIS Beta", true, None);
        let wake = MenuItem::new("Turn wake listening off", true, None);
        let exit = MenuItem::new("Exit", true, None);
        let install_update = MenuItem::new("Install downloaded update", false, None);
        let setup = MenuItem::new("Quick setup", true, None);
        menu.append_items(&[&show, &setup, &wake, &install_update, &exit])?;
        let mut pixels = Vec::with_capacity(32 * 32 * 4);
        for y in 0..32 {
            for x in 0..32 {
                let r = ((x - 16i32).pow(2) + (y - 16i32).pow(2)) as f32;
                pixels.extend_from_slice(if (110.0..215.0).contains(&r) {
                    &[111, 218, 234, 255]
                } else if r < 215.0 {
                    &[12, 24, 33, 255]
                } else {
                    &[0, 0, 0, 0]
                });
            }
        }
        let icon = TrayIconBuilder::new()
            .with_tooltip("JARVIS")
            .with_menu_on_left_click(false)
            .with_menu(Box::new(menu))
            .with_icon(Icon::from_rgba(pixels, 32, 32)?)
            .build()?;
        Ok(Self {
            _icon: icon,
            show,
            wake,
            exit,
            setup,
            install_update,
        })
    }
}

struct ChatMessage {
    user: bool,
    text: String,
}

pub struct Desktop {
    tour: Option<crate::walkthrough::Tour>,
    starting: bool,
    repaint: egui::Context,
    service: Option<Service>,
    shortcuts: Option<GlobalHotKeyManager>,
    talk: HotKey,
    dictate: HotKey,
    tray: Option<Tray>,
    update: Option<std::sync::mpsc::Receiver<Option<PathBuf>>>,
    downloaded_update: Option<PathBuf>,
    wake: bool,
    ready: bool,
    hidden: bool,
    mouse_until: Option<Instant>,
    fit_window: u8,
    guide: Option<Guide>,
    timer: Option<Instant>,
    exiting: bool,
    restart_probe: Option<Instant>,
    offline: bool,
    busy: bool,
    recording: bool,
    status: String,
    reply: String,
    transcript: VecDeque<ChatMessage>,
    activity: VecDeque<String>,
    terminal: VecDeque<String>,
    show_activity: bool,
    show_terminal: bool,
    draft: String,
    question: Option<Value>,
    camera: Option<crate::camera::Camera>,
    show_chat: bool,
    reactor: Reactor,
    audio_level: f32,
    audio_at: Option<Instant>,
    audio_source: String,
    audio_peaks: VecDeque<(f32, f32)>,
    request_started: Option<Instant>,
    task: Option<String>,
}

impl Desktop {
    pub fn new(cc: &eframe::CreationContext<'_>, args: Arguments) -> Self {
        let starting = !args.offline && crate::walkthrough::Tour::needed();
        let status = if args.offline {
            "Offline preview"
        } else {
            "Connecting to local services"
        }
        .to_owned();
        let dictate = HotKey::new(Some(Modifiers::CONTROL), Code::KeyB);
        let talk = HotKey::new(Some(Modifiers::CONTROL | Modifiers::SHIFT), Code::KeyB);
        let mut visuals = egui::Visuals::dark();
        visuals.override_text_color = Some(WHITE);
        visuals.extreme_bg_color = CARD;
        visuals.widgets.inactive.fg_stroke.color = WHITE;
        cc.egui_ctx.set_visuals(visuals);
        cc.egui_ctx.global_style_mut(|style| {
            let scroll = &mut style.spacing.scroll;
            scroll.foreground_color = false;
            scroll.floating_allocated_width = 13.0;
            scroll.floating_width = 4.0;
            scroll.bar_width = 6.0;
        });
        let reactor = Reactor::new(cc);
        let mut desktop = Self {
            repaint: cc.egui_ctx.clone(),
            starting,
            tour: starting.then(crate::walkthrough::Tour::new),
            service: None,
            shortcuts: None,
            talk,
            dictate,
            tray: None,
            update: None,
            downloaded_update: None,
            wake: true,
            ready: false,
            hidden: false,
            mouse_until: None,
            fit_window: 0,
            timer: None,
            guide: (!args.offline && env::var("JARVIS_GUIDED_TEST").as_deref() == Ok("1"))
                .then(Guide::default),
            exiting: false,
            restart_probe: None,
            offline: args.offline,
            busy: false,
            recording: false,
            status,
            reply: String::new(),
            transcript: VecDeque::new(),
            activity: VecDeque::new(),
            terminal: VecDeque::new(),
            show_activity: false,
            show_terminal: false,
            draft: String::new(),
            question: None,
            camera: None,
            show_chat: false,
            reactor,
            audio_level: 0.0,
            audio_at: None,
            audio_source: String::new(),
            audio_peaks: VecDeque::with_capacity(hologram::WAVE_POINTS),
            request_started: None,
            task: None,
        };
        if !starting && !args.offline {
            desktop.begin();
        }
        desktop
    }
    fn begin(&mut self) {
        self.starting = false;
        self.service = match Service::spawn(self.repaint.clone()) {
            Ok(service) => Some(service),
            Err(error) => {
                self.log(format!("Cannot start services. {error}"));
                None
            }
        };
        self.shortcuts = GlobalHotKeyManager::new().ok().and_then(|manager| {
            manager.register_all(&[self.talk, self.dictate]).ok()?;
            Some(manager)
        });
        self.tray = Tray::new().ok();
        self.update = crate::update::start(self.repaint.clone());
        if self.shortcuts.is_none() {
            self.log("Global hotkeys could not be registered");
        }
        if self.guide.is_none() {
            if view_request_path()
                .with_file_name("Hands")
                .join("owner.dpapi")
                .exists()
            {
                self.camera_command("on");
            } else {
                self.show_chat = true;
                self.chat_message(false,"Welcome to JARVIS Beta. Say Hey Jarvis, what time is it? Type help for more commands. To enable gestures, sit alone and say Jarvis, remember my face. This saves an encrypted face reference on this PC.");
                self.status = "Say Jarvis, remember my face to activate camera controls".into();
            }
        }
    }

    fn send(&mut self, kind: &str, value: Value) {
        if let Some(service) = &mut self.service {
            if let Err(error) = service.send(kind, value) {
                self.status = format!("Local service connection lost. {error}");
                self.ready = false;
            }
        }
    }

    fn log(&mut self, line: impl Into<String>) {
        self.activity.push_back(line.into());
        if self.activity.len() > 60 {
            self.activity.pop_front();
        }
    }

    fn terminal_line(&mut self, line: String) {
        self.terminal.push_back(line.chars().take(4000).collect());
        if self.terminal.len() > 60 {
            self.terminal.pop_front();
        }
    }

    fn chat_message(&mut self, user: bool, text: &str) {
        if !text.trim().is_empty() {
            let end = text.floor_char_boundary(text.len().min(MAX_REPLY_BYTES));
            self.transcript.push_back(ChatMessage {
                user,
                text: text[..end].to_owned(),
            });
            if self.transcript.len() > 400 {
                self.transcript.pop_front();
            }
        }
    }

    fn camera_message(&mut self, message: &str) {
        self.log(message.to_owned());
        self.status = message.into();
        self.chat_message(false, message);
        if !self.busy {
            self.reply = message.into();
        }
        self.send("speak", json!(message));
    }

    fn camera_command(&mut self, action: &str) {
        if action == "off" || (action == "toggle" && !self.hidden) {
            self.hide();
            if action == "off" {
                self.camera_message("Camera off, Sir.");
            }
            return;
        }
        if action == "mouse" {
            if self.camera.as_ref().is_some_and(|c| c.live)
                && !self.busy
                && self.question.is_none()
                && !self.offline
            {
                let until = Instant::now() + Duration::from_secs(120);
                self.camera.as_mut().unwrap().start_mouse(until);
                self.mouse_until = Some(until);
                self.repaint
                    .send_viewport_cmd(ViewportCommand::Visible(false));
            } else {
                self.camera_message("Open the camera and finish verification first, Sir.");
            }
            return;
        }
        if matches!(action, "on" | "toggle" | "enroll" | "check") {
            self.reveal();
        }
        match action {
            "browser" => {
                self.send("browser", Value::Null);
                return;
            }
            "chat" | "activity" | "terminal" | "clear" => {
                self.show_chat = action == "chat";
                self.show_activity = action == "activity";
                self.show_terminal = action == "terminal";
                if action == "clear" {
                    return;
                }
                self.reveal();
            }
            _ => {}
        }
        if action == "reset" {
            if let Some(camera) = &mut self.camera {
                camera.hands.pose = Default::default();
                self.camera_message("Reactor reset.");
            }
            return;
        }
        if self.camera.is_some() {
            if action == "check" && self.camera.as_ref().is_some_and(|c| c.live) {
                self.camera_message("You matched at startup, Sir. Face checking is off.");
            } else if action == "enroll" {
                self.camera_message("Turn off the camera before enrollment.");
            }
            return;
        }
        if self.offline {
            return;
        }
        let enroll = action == "enroll";
        if !enroll
            && !view_request_path()
                .with_file_name("Hands")
                .join("owner.dpapi")
                .exists()
        {
            self.show_chat = true;
            return;
        }
        match crate::camera::Camera::start(enroll, self.repaint.clone()) {
            Ok(camera) => {
                self.camera = Some(camera);
                if enroll {
                    self.show_chat = false;
                }
                if enroll {
                    self.camera_message("Look at the camera and hold still, Sir.");
                }
            }
            Err(error) => {
                self.show_chat = true;
                self.camera_message(&error.to_string());
            }
        }
    }

    fn timer_command(&mut self, value: &Value) {
        let now = Instant::now();
        let reply = match (value.as_str(), self.timer, value.as_u64()) {
            (Some("cancel"), Some(_), _) => {
                self.timer = None;
                "Timer cancelled, Sir.".to_owned()
            }
            (_, Some(end), _) => {
                let left = end.saturating_duration_since(now).as_secs_f64().ceil() as u64;
                format!(
                    "{} minutes and {} seconds remaining, Sir.",
                    left / 60,
                    left % 60
                )
            }
            (_, None, Some(seconds @ 1..=86400)) => {
                self.timer = Some(now + Duration::from_secs(seconds));
                if seconds % 60 == 0 {
                    format!("{} minute timer started, Sir.", seconds / 60)
                } else {
                    format!("{seconds} second timer started, Sir.")
                }
            }
            (Some("invalid"), _, _) => {
                "Choose a timer between one second and 24 hours, Sir.".into()
            }
            _ => "No timer is running, Sir.".into(),
        };
        self.camera_message(&reply);
    }

    fn handle(&mut self, event: Value) {
        let Some(kind) = event["kind"].as_str() else {
            return;
        };
        let value = &event["value"];
        let text = value.as_str().unwrap_or_default();
        match kind {
            "camera_command" => self.camera_command(text),
            "snap_sound" => {
                if let Some(c) = self.camera.as_mut().filter(|c| c.live)
                    && let Some(onset) = value.as_f64()
                    && let Ok(now) =
                        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)
                {
                    c.hands.snap_sound(now.as_secs_f64() - onset);
                }
            }
            "timer" => self.timer_command(value),
            "ready" => {
                self.ready = true;
                self.status.clear();
            }
            "offline" => {
                self.ready = false;
                self.busy = false;
                self.status = text.into();
            }
            "desktop_ready" => self.log("Computer Use ready"),
            "recording" => {
                self.recording = true;
                self.status = text.into();
                self.send("activity", Value::Null);
            }
            "transcribing" => self.status = "Transcribing locally".into(),
            "transcript" if !text.is_empty() => self.status = text.into(),
            "dictated" => {
                self.draft = text.into();
                if !self.hidden {
                    self.show_chat = true;
                }
            }
            "voice_ready" => {
                self.recording = false;
                self.send("activity", Value::Null);
                if !self.busy {
                    self.status.clear();
                }
            }
            "user" => {
                self.chat_message(true, text);
                self.busy = true;
                self.reply.clear();
                self.request_started = Some(Instant::now());
                self.task = None;
                self.status = "Working".into();
            }
            "delta" if self.reply.len() < MAX_REPLY_BYTES => self.reply.push_str(text),
            "complete" => {
                self.busy = false;
                self.request_started = None;
                if !text.is_empty() {
                    self.chat_message(false, text);
                    self.reply = text.into();
                } else if !self.reply.is_empty() {
                    let reply = self.reply.clone();
                    self.chat_message(false, &reply);
                }
                let overflow = self
                    .reply
                    .to_lowercase()
                    .contains("conversation has grown too long");
                if overflow {
                    self.status = "The conversation reached its context limit".into();
                } else if !self.reply.trim().is_empty() {
                    if !self.recording {
                        self.status.clear();
                    }
                    self.send("speak", json!(self.reply));
                }
            }
            "history_row" => {
                if let Some(text) = value["text"].as_str() {
                    let user = value["role"].as_str() == Some("user");
                    self.chat_message(user, text);
                    if !user {
                        self.reply = text.into();
                    }
                }
            }
            "tool" => {
                let name = value["name"].as_str().unwrap_or("tool");
                if name == "computer_use" && !self.hidden {
                    self.hide();
                }
                if name == "terminal" {
                    self.show_terminal = true;
                }
                let mut action = name.replace('_', " ");
                for detail in ["action", "app"] {
                    if let Some(detail) = value[detail].as_str() {
                        action.push_str(" · ");
                        action.push_str(detail);
                    }
                }
                if let Some(command) = value["command"].as_str() {
                    self.terminal_line(format!("> {command}"));
                }
                self.log(&action);
                self.task = match name {
                    "computer_use" => {
                        Some("I will use the application and verify the result, Sir.".into())
                    }
                    "terminal" => Some("I will run the command and check the result, Sir.".into()),
                    "browser" => Some("I will check the browser, Sir.".into()),
                    "read_file" | "search_files" => {
                        Some("I will check the relevant files, Sir.".into())
                    }
                    _ => self.task.take(),
                };
                self.status = action;
            }
            "activity" => self.log(text),
            "retrying" => {
                self.reply.clear();
                self.status = "Checking the request".into();
                self.log(text);
            }
            "terminal_status" | "terminal_output" => self.terminal_line(text.into()),
            "audio_level" => {
                if let Some(level) = value[1].as_f64() {
                    let source = value[0].as_str().unwrap_or_default();
                    if self.audio_source != source
                        || self
                            .audio_at
                            .is_some_and(|at| at.elapsed() > Duration::from_millis(330))
                    {
                        self.audio_source = source.to_owned();
                        self.audio_peaks.clear();
                    }
                    if let (Some(low), Some(high)) = (value[2].as_array(), value[3].as_array()) {
                        for (low, high) in low.iter().zip(high).take(hologram::WAVE_POINTS) {
                            if let (Some(low), Some(high)) = (low.as_f64(), high.as_f64()) {
                                if self.audio_peaks.len() == hologram::WAVE_POINTS {
                                    self.audio_peaks.pop_front();
                                }
                                self.audio_peaks.push_back((low as f32, high as f32));
                            }
                        }
                    }
                    self.audio_level = (level as f32 * 8.0).clamp(0.0, 1.0);
                    self.audio_at = Some(Instant::now());
                }
            }
            "spoken" => {
                self.send("activity", Value::Null);
                self.audio_at = None;
                self.audio_peaks.clear();
                self.status = if self.busy {
                    "Working".into()
                } else {
                    String::new()
                };
            }
            "approval" => {
                self.question = Some(value.clone());
                self.open_view();
            }
            "settled" => self.question = None,
            "new_chat" => {
                self.reply.clear();
                self.status.clear();
            }
            "queued" => self.status = "Follow-up queued".into(),
            "followup" => self.status = "Listening for a follow-up".into(),
            "followup_expired" if !self.busy => self.status.clear(),
            "model_idle" => self.status.clear(),
            "error" => {
                self.busy = false;
                self.request_started = None;
                self.task = None;
                self.status = text.into();
            }
            "notice" => self.status = text.into(),
            _ => {}
        }
    }

    fn hide(&mut self) {
        self.camera = None;
        self.hidden = true;
        self.mouse_until = None;
        self.show_activity = false;
        self.show_terminal = false;
        self.show_chat = false;
        self.repaint
            .send_viewport_cmd(ViewportCommand::Visible(false));
    }
    fn reveal(&mut self) {
        self.fit_window = 4;
        self.status.clear();
        self.hidden = false;
        if self.mouse_until.take().is_some()
            && let Some(c) = self.camera.as_mut()
        {
            c.stop_mouse();
        }
        for cmd in [
            ViewportCommand::Visible(true),
            ViewportCommand::Minimized(false),
            ViewportCommand::Fullscreen(true),
            ViewportCommand::Focus,
        ] {
            self.repaint.send_viewport_cmd(cmd);
        }
    }
    fn open_view(&mut self) {
        self.camera_command("on");
    }

    fn pump_mouse(&mut self) {
        let Some(until) = self.mouse_until else {
            return;
        };
        if Instant::now() >= until || self.question.is_some() {
            self.hide();
            return;
        }
        let Some(c) = self.camera.as_mut() else {
            self.hide();
            return;
        };
        match c.mouse_heartbeat(!self.busy && !self.recording) {
            None => {
                self.hide();
                self.send("guide", json!("Camera lost. Hand mouse off, Sir."));
            }
            Some(true) => self.send(
                "guide",
                json!("Tracking active. Point with one finger, Sir."),
            ),
            Some(false) => {}
        }
    }

    fn submit(&mut self) {
        let text = self.draft.trim();
        if text.is_empty() || !self.ready {
            return;
        }
        if let Some(question) = &self.question {
            self.send("answer", json!({"prompt":question, "answer":text}));
        } else {
            let (kind, body) = match text {
                "/new" => ("new", Value::Null),
                "/compress" => ("compact", Value::Null),
                _ => ("submit", json!(text)),
            };
            self.send(kind, body);
        }
        self.draft.clear();
    }

    fn input(&mut self, ui: &mut egui::Ui) {
        egui::Frame::new()
            .fill(CARD)
            .corner_radius(23)
            .inner_margin(egui::Margin {
                left: 18,
                right: 10,
                top: 7,
                bottom: 7,
            })
            .show(ui, |ui| {
                ui.spacing_mut().interact_size.y = 32.0;
                ui.horizontal(|ui| {
                    let width =
                        (ui.available_width() - 64.0 - 2.0 * ui.spacing().item_spacing.x).max(28.0);
                    let text = ui.add(
                        egui::TextEdit::singleline(&mut self.draft)
                            .frame(egui::Frame::NONE)
                            .desired_width(width)
                            .vertical_align(egui::Align::Center)
                            .hint_text("Ask JARVIS"),
                    );
                    let enter =
                        text.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter));
                    if control(ui, Control::Mic, "Dictate · Ctrl+B", self.recording).clicked() {
                        self.send("record", json!(true));
                    }
                    let can_stop = self.busy && self.draft.trim().is_empty();
                    let (icon, label) = if can_stop {
                        (Control::Stop, "Stop")
                    } else {
                        (Control::Send, "Send")
                    };
                    let clicked = control(ui, icon, label, false).clicked();
                    if clicked && can_stop {
                        self.request_started = None;
                        self.send("stop", Value::Null);
                    } else if clicked || enter {
                        self.submit();
                        text.request_focus();
                    }
                });
            });
    }

    fn header(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            if let Some(end) = self.timer {
                let left = end
                    .saturating_duration_since(Instant::now())
                    .as_secs_f64()
                    .ceil() as u64;
                ui.label(
                    egui::RichText::new(format!("{:02}:{:02}", left / 60, left % 60))
                        .monospace()
                        .color(Color32::from_rgb(122, 224, 255)),
                );
            }
        });
    }

    fn status_line(&self, ui: &mut egui::Ui) {
        if !self.status.is_empty() {
            ui.add(egui::Label::new(egui::RichText::new(&self.status).small()).truncate());
        }
    }

    fn chat_row(ui: &mut egui::Ui, user: bool, text: &str) {
        if user {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
                egui::Frame::new()
                    .fill(CARD)
                    .corner_radius(18)
                    .inner_margin(egui::Margin::symmetric(15, 11))
                    .show(ui, |ui| {
                        ui.set_max_width(ui.available_width() * 0.83);
                        ui.add(
                            egui::Label::new(egui::RichText::new(text).size(16.0))
                                .wrap()
                                .selectable(true),
                        );
                    });
            });
        } else {
            ui.add(egui::Label::new(
                egui::RichText::new("JARVIS").size(12.0).strong(),
            ));
            ui.add(
                egui::Label::new(egui::RichText::new(text).size(17.0))
                    .wrap()
                    .selectable(true),
            );
        }
        ui.add_space(19.0);
    }

    fn drawer(
        ui: &mut egui::Ui,
        rect: egui::Rect,
        title: &str,
        lines: &VecDeque<String>,
        terminal: bool,
        scroll: f32,
    ) {
        ui.scope_builder(egui::UiBuilder::new().id_salt(title).max_rect(rect), |ui| {
            ui.set_clip_rect(rect.intersect(ui.clip_rect()));
            ui.set_width(rect.width());
            egui::Frame::new()
                .fill(Color32::from_gray(13))
                .corner_radius(19)
                .inner_margin(15)
                .show(ui, |ui| {
                    ui.set_min_size(Vec2::new(
                        (rect.width() - 30.0).max(1.0),
                        (rect.height() - 30.0).max(1.0),
                    ));
                    ui.label(egui::RichText::new(title).size(16.0).strong());
                    ui.add_space(12.0);
                    egui::ScrollArea::vertical()
                        .stick_to_bottom(true)
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            if scroll != 0. {
                                ui.scroll_with_delta_animation(
                                    Vec2::Y * scroll,
                                    egui::style::ScrollAnimation::none(),
                                );
                            }
                            if lines.is_empty() {
                                ui.label(if terminal {
                                    "No commands yet"
                                } else {
                                    "No activity yet"
                                });
                            }
                            for line in lines {
                                let text = egui::RichText::new(line).size(13.0);
                                ui.add(
                                    egui::Label::new(if terminal {
                                        text.monospace()
                                    } else {
                                        text
                                    })
                                    .wrap()
                                    .selectable(true),
                                );
                                ui.add_space(7.0);
                            }
                        });
                });
        });
    }

    fn workspace(&mut self, ui: &mut egui::Ui) {
        let area = ui.available_rect_before_wrap();
        let sidebar = (area.width() * 0.23)
            .clamp(170.0, 317.0)
            .min((area.width() - 310.0).max(0.0) / 2.0);
        let left = ui
            .ctx()
            .animate_bool(egui::Id::new("left drawer"), self.show_activity)
            * sidebar;
        let right = ui
            .ctx()
            .animate_bool(egui::Id::new("right drawer"), self.show_terminal)
            * sidebar;
        let center = egui::Rect::from_min_max(
            area.min + Vec2::new(left, 0.0),
            area.max - Vec2::new(right, 0.0),
        );
        self.larp_workspace(ui, center);
        let scroll = |target: &str| {
            self.camera
                .as_ref()
                .filter(|c| c.live && c.hands.scroll_target == Some(target))
                .map_or(0., |c| c.hands.scroll)
        };
        if left > 40.0 {
            let bounds = egui::Rect::from_min_max(
                area.min,
                Pos2::new(area.left() + left - 12.0, area.bottom()),
            );
            Self::drawer(
                ui,
                bounds,
                "Activity",
                &self.activity,
                false,
                scroll("Activity"),
            );
        }
        if right > 40.0 {
            let bounds = egui::Rect::from_min_max(
                Pos2::new(area.right() - right + 12.0, area.top()),
                area.max,
            );
            Self::drawer(
                ui,
                bounds,
                "Terminal",
                &self.terminal,
                true,
                scroll("Terminal"),
            );
        }
    }

    fn audio_intensity(&self) -> f32 {
        self.audio_at.map_or(0.0, |time| {
            self.audio_level * (1.0 - time.elapsed().as_secs_f32() * 3.2).max(0.0)
        })
    }

    fn transcript_view(&self, ui: &mut egui::Ui, max_height: f32) {
        egui::ScrollArea::vertical()
            .stick_to_bottom(true)
            .auto_shrink([false, false])
            .max_height(max_height)
            .show(ui, |ui| {
                if let Some(camera) = &self.camera
                    && camera.hands.scroll_target == Some("Chat")
                    && camera.hands.scroll != 0.
                {
                    ui.scroll_with_delta_animation(
                        Vec2::Y * camera.hands.scroll,
                        egui::style::ScrollAnimation::none(),
                    );
                }
                for message in &self.transcript {
                    Self::chat_row(ui, message.user, &message.text);
                }
                if let Some(prompt) = self
                    .question
                    .as_ref()
                    .and_then(|question| question["question"].as_str())
                {
                    Self::chat_row(ui, false, prompt);
                } else if self.busy && !self.reply.is_empty() {
                    Self::chat_row(ui, false, &self.reply);
                }
            });
    }

    fn larp_workspace(&mut self, ui: &mut egui::Ui, area: egui::Rect) {
        let level = self.audio_intensity();
        let working = self.busy || self.recording;
        let center = area.center();
        let diameter = (area.height() * 0.53).min(area.width() * 0.67);
        let stage =
            egui::Rect::from_center_size(center - Vec2::Y * 55.0, Vec2::splat(diameter * 1.48));
        let dt = ui.input(|input| input.stable_dt);
        let manual = self
            .camera
            .as_mut()
            .filter(|c| c.live)
            .map(|c| c.hands.display_pose(dt));
        if self
            .camera
            .as_ref()
            .is_none_or(|c| c.live && c.mesh.is_none())
        {
            hologram::stage(ui, stage, working, level);
            let size = diameter * 0.49 * manual.unwrap_or_default().zoom.exp();
            let avatar = egui::Rect::from_center_size(stage.center(), Vec2::splat(size + 20.0));
            ui.scope_builder(
                egui::UiBuilder::new().id_salt("hologram").max_rect(avatar),
                |ui| {
                    self.reactor
                        .show_pose(ui, size, working, level.max(0.32), manual);
                },
            );
            ui.painter().text(
                stage.center() + Vec2::Y * diameter * 0.57,
                egui::Align2::CENTER_CENTER,
                "J . A . R . V . I . S",
                egui::FontId::proportional((diameter * 0.062).clamp(18.0, 40.0)),
                WHITE,
            );
        }
        if let Some(c) = self.camera.as_ref() {
            if c.matched.is_none() {
                hologram::face_scan(ui, stage, c.enrolling, c.mesh.as_deref());
            }
        }
        let dock = Pos2::new(center.x, area.bottom() - 34.0);
        if let Some(c) = self.camera.as_mut().filter(|c| c.live) {
            if c.hands.confirm_selection() {
                self.show_chat = !self.show_chat;
                let label = if self.show_chat {
                    "Chat opened"
                } else {
                    "Chat closed"
                };
                c.hands.feedback(label);
                self.send("snap_used", Value::Null);
                self.send("snap_action", json!(label));
            }
        }
        let wave = egui::Rect::from_center_size(
            dock - Vec2::Y * 51.0,
            Vec2::new(area.width().min(330.0), 26.0),
        );
        let age = self
            .audio_at
            .map_or(1.0, |time| time.elapsed().as_secs_f32());
        hologram::waveform(
            ui.painter(),
            wave,
            &self.audio_peaks,
            (1.0 - age * 3.2).clamp(0.0, 1.0),
            self.audio_source == "Microphone",
        );

        if let Some(hands) = self
            .camera
            .as_ref()
            .filter(|camera| camera.live)
            .map(|camera| &camera.hands)
        {
            hands.draw(ui.painter(), area);
        }
        if self.show_chat || self.question.is_some() {
            let width = area.width().min(470.0);
            let height = (area.height() - 122.0).clamp(140.0, 560.0);
            egui::Window::new("Conversation")
                .id(egui::Id::new("floating chat"))
                .collapsible(false)
                .constrain_to(area)
                .default_pos(Pos2::new(area.right() - width, area.top()))
                .default_size([width - 30.0, height - 60.0])
                .frame(
                    egui::Frame::window(ui.style())
                        .fill(Color32::from_rgba_unmultiplied(4, 17, 29, 229))
                        .stroke(Stroke::new(1.0_f32, Color32::from_rgb(38, 128, 172))),
                )
                .show(ui.ctx(), |ui| {
                    self.transcript_view(ui, (ui.available_height() - 86.0).max(40.0));
                    self.input(ui);
                    self.status_line(ui);
                });
        } else {
            let message = if self.status.is_empty() {
                &self.reply
            } else {
                &self.status
            };
            if !message.is_empty() {
                let bounds = egui::Rect::from_center_size(
                    dock - Vec2::Y * 95.0,
                    Vec2::new(area.width().min(600.0), 40.0),
                );
                ui.scope_builder(egui::UiBuilder::new().max_rect(bounds), |ui| {
                    ui.centered_and_justified(|ui| {
                        if ui
                            .add(egui::Label::new(message).truncate().sense(Sense::click()))
                            .clicked()
                        {
                            self.show_chat = true;
                        }
                    });
                });
            }
        }
    }

    fn restart_idle(&self) -> bool {
        self.timer.is_none()
            && self.ready
            && !self.offline
            && !self.busy
            && !self.recording
            && self.camera.is_none()
            && self.draft.is_empty()
            && self.question.is_none()
            && self.wake
            && !self.exiting
    }

    fn guide_step(&mut self) {
        let Some(mut g) = self.guide.take() else {
            return;
        };
        if !g.started {
            if self.ready {
                g.started = true;
                self.camera_command("on");
            }
            self.guide = Some(g);
            return;
        }
        let Some(c) = self.camera.as_ref() else {
            return;
        };
        if let Some(start) = c.matched {
            let sec = start.elapsed().as_secs();
            if g.snap_start.is_none() && (sec >= 36 || (g.zoom_frames >= 12 && sec >= 19)) {
                g.snap_start = Some(sec);
            }
            let step = if g.snap_start.is_some() {
                2
            } else if g.pair_frames >= 8 && sec >= 8 {
                1
            } else {
                0
            };
            if g.snap_start.is_some_and(|at| sec >= at + 18) {
                self.camera = None;
                self.send("guide", json!("Test complete. Camera off, Sir."));
                return;
            }
            if g.step != Some(step) {
                g.step = Some(step);
                self.send("guide", json!(CUES[step]));
            } else if step == 0 && sec >= 16 && !g.prompted {
                g.prompted = true;
                self.send(
                    "guide",
                    json!("Move a little farther back. Show both palms at shoulder height."),
                );
            } else if let Some((t, n, f, p, b, v, a)) = c.hands.sample()
                && g.last != Some(t)
            {
                g.last = Some(t);
                let pose = c.hands.pose;
                if step == 0 {
                    g.pair_frames = if n == 2 { g.pair_frames + 1 } else { 0 };
                }
                if step == 1 && n == 2 && b && pose.zoom != g.pose.zoom {
                    g.zoom_frames += 1;
                }
                for (sum, add) in g.counts.iter_mut().zip([
                    true,
                    n > 0,
                    n == 2,
                    f,
                    p,
                    b,
                    v,
                    a.is_some() && a != g.snap,
                    pose.rotation.0 != g.pose.rotation.0,
                    pose.zoom != g.pose.zoom,
                ]) {
                    *sum += add as u32;
                }
                g.snap = a;
                g.pose = pose;
                if sec != g.sec {
                    g.sec = sec;
                    g.report.push_str(&format!("{} {:?}\n", sec, g.counts));
                    g.counts = [0; 10];
                    let _ = std::fs::write(
                        view_request_path().with_file_name("gesture-test.txt"),
                        &g.report,
                    );
                }
            }
        }
        self.guide = Some(g);
    }

    fn check_timer(&mut self) {
        if self.timer.is_some_and(|end| Instant::now() >= end) {
            self.timer = None;
            self.camera_message("Time is up, Sir.");
        }
    }
    fn poll(&mut self, ctx: &egui::Context) {
        self.check_timer();
        self.guide_step();
        let token = format!("update-{}", std::process::id());
        let update = view_request_path().with_file_name(&token);
        if self.restart_idle()
            && self
                .restart_probe
                .is_none_or(|t| t.elapsed() >= Duration::from_secs(1))
        {
            self.restart_probe = Some(Instant::now());
            if update.is_file()
                && update
                    .metadata()
                    .and_then(|m| m.modified())
                    .ok()
                    .and_then(|t| t.elapsed().ok())
                    .is_some_and(|age| age < Duration::from_secs(30))
            {
                self.send("check_restart", json!(token));
            }
        }
        if !self.offline {
            let path = view_request_path();
            if std::fs::read_to_string(&path).is_ok() {
                let _ = std::fs::remove_file(path);
                self.send("relaunch", Value::Null);
                self.open_view();
                ctx.send_viewport_cmd(ViewportCommand::Minimized(false));
                ctx.send_viewport_cmd(ViewportCommand::Visible(true));
                ctx.send_viewport_cmd(ViewportCommand::Focus);
            }
        }
        while let Some(event) = self
            .service
            .as_ref()
            .and_then(|service| service.events.try_recv().ok())
        {
            if event["kind"] == "restart_idle"
                && event["value"] == token
                && self.restart_idle()
                && std::fs::remove_file(&update).is_ok()
            {
                self.exiting = true;
                ctx.send_viewport_cmd(ViewportCommand::Close);
                return;
            }
            self.handle(event);
        }
        while let Ok(event) = GlobalHotKeyEvent::receiver().try_recv() {
            if event.state == HotKeyState::Pressed {
                if event.id == self.talk.id() {
                    self.send("record", json!(false));
                }
                if event.id == self.dictate.id() {
                    self.send("record", json!(true));
                }
            }
        }
        if let Some(result) = self.update.as_ref().and_then(|check| check.try_recv().ok()) {
            self.update = None;
            self.downloaded_update = result;
            if let Some(tray) = &self.tray {
                tray.install_update
                    .set_enabled(self.downloaded_update.is_some());
            }
        }
        while let Ok(event) = MenuEvent::receiver().try_recv() {
            if let Some(tray) = &self.tray {
                if event.id == *tray.exit.id() {
                    self.exiting = true;
                    ctx.send_viewport_cmd(ViewportCommand::Close);
                } else if event.id == *tray.install_update.id() {
                    if let Some(installer) = &self.downloaded_update {
                        match crate::update::launch(installer) {
                            Ok(_) => {
                                self.exiting = true;
                                ctx.send_viewport_cmd(ViewportCommand::Close);
                            }
                            Err(error) => {
                                self.log(format!("Cannot open the update installer. {error}"))
                            }
                        }
                    }
                } else if event.id == *tray.setup.id() {
                    self.reveal();
                    self.tour = Some(crate::walkthrough::Tour::new());
                } else if event.id == *tray.show.id() {
                    self.open_view();
                    ctx.send_viewport_cmd(ViewportCommand::Minimized(false));
                    ctx.send_viewport_cmd(ViewportCommand::Visible(true));
                    ctx.send_viewport_cmd(ViewportCommand::Focus);
                } else if event.id == *tray.wake.id() {
                    self.wake = !self.wake;
                    tray.wake.set_text(if self.wake {
                        "Turn wake listening off"
                    } else {
                        "Turn wake listening on"
                    });
                    self.send("wake", json!(self.wake));
                }
            }
        }
        while let Ok(event) = TrayIconEvent::receiver().try_recv() {
            if matches!(
                event,
                TrayIconEvent::Click {
                    button: MouseButton::Left,
                    button_state: MouseButtonState::Up,
                    ..
                }
            ) {
                self.open_view();
                ctx.send_viewport_cmd(ViewportCommand::Minimized(false));
                ctx.send_viewport_cmd(ViewportCommand::Visible(true));
                ctx.send_viewport_cmd(ViewportCommand::Focus);
            }
        }
        if self.busy
            && !self.recording
            && self
                .request_started
                .is_some_and(|start| start.elapsed() >= Duration::from_secs(3))
        {
            if let Some(task) = self.task.take() {
                self.request_started = None;
                self.send("ack", json!(task));
            }
        }
    }
}

impl eframe::App for Desktop {
    fn on_exit(&mut self, gl: Option<&eframe::glow::Context>) {
        if let Some(gl) = gl {
            self.reactor.destroy(gl);
        }
    }
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        // Keep launch requests, service events and hotkeys responsive even
        // when eframe has no visible viewport to paint.
        if self.starting {
            return;
        }
        self.poll(ctx);
        self.pump_mouse();
        ctx.request_repaint_after(Duration::from_millis(if self.mouse_until.is_some() {
            25
        } else {
            80
        }));
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        if self.tour.is_some() {
            if ctx.input(|i| i.viewport().close_requested()) && self.starting {
                return;
            }
            if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
                if self.starting {
                    ctx.send_viewport_cmd(ViewportCommand::Close);
                } else {
                    self.tour = None;
                }
                return;
            }
            if self.tour.as_mut().unwrap().show(ui) {
                self.tour = None;
                if self.starting {
                    self.begin();
                } else {
                    self.send("reload_mic", Value::Null);
                    self.update = crate::update::start(ctx.clone());
                }
            }
            return;
        }
        if ctx.input(|i| i.viewport().close_requested()) && !self.exiting && !self.offline {
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            self.hide();
        }
        if self.offline && ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            ctx.send_viewport_cmd(ViewportCommand::Close);
            return;
        }
        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.hide();
        }
        if ctx.input(|i| i.key_pressed(egui::Key::F1)) {
            self.show_chat = !self.show_chat;
        }
        if self.hidden || self.mouse_until.is_some() {
            return;
        }
        let rect = ui.max_rect();
        if self.fit_window > 0
            && let Some(size) = ctx.input(|i| i.viewport().monitor_size)
        {
            self.fit_window -= 1;
            if (rect.size() - size).length() > 2. {
                ctx.send_viewport_cmd(ViewportCommand::OuterPosition(Pos2::ZERO));
                ctx.send_viewport_cmd(ViewportCommand::InnerSize(size));
            }
        }
        ui.painter().rect_filled(rect, 0., Color32::BLACK);
        if let Some(camera) = self.camera.as_mut() {
            camera.hands.scroll_target = if self.show_chat || self.question.is_some() {
                Some("Chat")
            } else if self.show_terminal {
                Some("Terminal")
            } else if self.show_activity {
                Some("Activity")
            } else {
                None
            };
            match camera.paint(ui, rect) {
                Ok(Some(message)) => self.camera_message(message),
                Err(message) => {
                    self.camera = None;
                    self.show_chat = true;
                    self.camera_message(message);
                }
                Ok(None) => {}
            }
        }
        egui::Frame::new().inner_margin(25).show(ui, |ui| {
            ui.set_min_size(ui.available_size());
            self.header(ui);
            self.workspace(ui);
        });
        let interval = match crate::edition() {
            "Lite" => 33,
            "Pro" => 8,
            _ => 16,
        };
        ctx.request_repaint_after(Duration::from_millis(interval));
    }

    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        [0.0, 0.0, 0.0, 0.0]
    }
}

impl Drop for Desktop {
    fn drop(&mut self) {
        if let Some(shortcuts) = &self.shortcuts {
            let _ = shortcuts.unregister_all(&[self.talk, self.dictate]);
        }
    }
}

#[test]
fn focus_timer_never_replaces_running_timer_and_expires_once() {
    let ctx = egui::Context::default();
    let cc = eframe::CreationContext::_new_kittest(ctx.clone());
    let mut app = Desktop::new(&cc, Arguments { offline: true });
    app.ready = true;
    app.handle(json!({"kind":"timer","value":1500}));
    assert!(app.timer.unwrap().duration_since(Instant::now()).as_secs() >= 1498);
    let end = app.timer.unwrap();
    app.timer_command(&json!(60));
    assert_eq!(app.timer, Some(end));
    app.timer_command(&json!("cancel"));
    assert!(app.timer.is_none());
    app.timer = Some(Instant::now());
    app.check_timer();
    let count = app.transcript.len();
    assert_eq!(app.reply, "Time is up, Sir.");
    app.check_timer();
    assert_eq!(app.transcript.len(), count);
    assert!(app.timer.is_none());
}

#[cfg(test)]
#[test]
fn snap_opens_visible_chat_once_in_hologram() {
    use crate::hands::tests::frame;
    let ctx = egui::Context::default();
    let cc = eframe::CreationContext::_new_kittest(ctx.clone());
    let mut app = Desktop::new(&cc, Arguments { offline: true });
    let screen = egui::Rect::from_min_size(Pos2::ZERO, Vec2::new(3440., 1440.));
    let uv = egui::Rect::from_min_max(Pos2::ZERO, Pos2::new(1., 1.));
    app.camera = Some(crate::camera::Camera::simulated());
    for (x, y, finger) in [
        (1816. / 3440., 1406. / 1440., 1),
        (0.4, 0.5, 0),
        (0.6, 0.5, 1),
        (0.4, 0.5, 2),
        (0.6, 0.5, 3),
    ] {
        app.show_chat = false;
        let h = &mut app.camera.as_mut().unwrap().hands;
        *h = Default::default();
        h.update(
            screen,
            uv,
            &frame(&[(0, x, y, finger)]),
            Instant::now() - Duration::from_millis(55),
        );
        h.update(screen, uv, &frame(&[(0, x, y, 4)]), Instant::now());
        h.snap_sound(0.03);
        for _ in 0..3 {
            let _ = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(screen),
                    ..Default::default()
                },
                |ui| {
                    app.larp_workspace(ui, screen);
                },
            );
            assert!(app.show_chat, "x={x} finger={finger}");
            app.camera.as_mut().unwrap().hands.tick();
        }
        let chat = ctx
            .memory(|m| m.area_rect(egui::Id::new("floating chat")))
            .unwrap();
        assert!(screen.contains(chat.center()) && chat.width() > 200. && chat.height() > 100.);
    }
}

#[test]
fn double_clap_releases_camera_and_reopens_without_palms() {
    let ctx = egui::Context::default();
    let cc = eframe::CreationContext::_new_kittest(ctx);
    let mut app = Desktop::new(&cc, Arguments { offline: true });
    app.camera = Some(crate::camera::Camera::simulated());
    app.mouse_until = Some(Instant::now() + Duration::from_secs(60));
    app.handle(json!({"kind":"camera_command","value":"toggle"}));
    assert!(app.hidden && app.camera.is_none() && app.mouse_until.is_none());
    app.handle(json!({"kind":"camera_command","value":"toggle"}));
    assert!(!app.hidden && app.mouse_until.is_none());
    app.camera_command("mouse");
    assert!(app.mouse_until.is_none());
}
