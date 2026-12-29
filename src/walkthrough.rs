use eframe::egui::{self, Color32, RichText, Vec2};
use std::fs;

pub struct Tour {
    page: usize,
    own: bool,
    updates: bool,
    error: bool,
    profile: std::path::PathBuf,
    models: ModelChoice,
}
fn setting(name: &str) -> std::path::PathBuf {
    crate::desktop::view_request_path().with_file_name(name)
}
impl Tour {
    pub fn needed() -> bool {
        !setting("quick-setup-v4").is_file()
    }
    pub fn new() -> Self {
        Self {
            page: 0,
            own: crate::local_ai::own(),
            updates: fs::read_to_string(setting("online-updates.txt"))
                .is_ok_and(|s| s.trim() == "on"),
            error: false,
            models: ModelChoice::default(),
            profile: setting("quick-setup-v4"),
        }
    }
    fn save(&self) -> std::io::Result<()> {
        fs::write(
            self.profile.with_file_name("online-updates.txt"),
            if self.updates { "on" } else { "off" },
        )?;
        fs::write(&self.profile, "done")
    }
    pub fn show(&mut self, ui: &mut egui::Ui) -> bool {
        let (title, body, sample) = match self.page {
            0 if self.own => (
                "Connect your local AI",
                "Load a model in LM Studio or another OpenAI-compatible server. Start it on 127.0.0.1 port 1234. JARVIS uses its first model for chat. Built-in commands work without it.",
                "",
            ),
            0 => (
                "Choose your local AI",
                "Lite is ready offline. Choose a larger model for more capable answers. JARVIS downloads only your choice and runs a local speed check before switching.",
                "",
            ),
            1 => (
                "Ask by voice or text",
                "After setup, JARVIS listens for its name. Use an English Windows speech pack and allow microphone access. Press F1 to show or hide chat, then type and press Enter.",
                "“Hey Jarvis, what time is it?”",
            ),
            2 => (
                "Try hand control",
                "Optional. Sit alone and say “Jarvis, remember my face” to save an encrypted reference on this PC. After verification, say “Jarvis, track my hand”. Point to move, tap thumb and index finger to click.",
                "“Jarvis, show camera” ends mouse mode.",
            ),
            _ => (
                "Make it yours",
                "Escape hides JARVIS. Right-click its tray icon to turn wake listening off, reopen Quick setup or exit. Run System Check from Start if you need help.",
                "Updates require internet and your approval to install.",
            ),
        };
        let cyan = Color32::from_rgb(113, 225, 249);
        let muted = Color32::from_rgb(183, 200, 215);
        let screen = ui.max_rect();
        ui.painter()
            .rect_filled(screen, 0, Color32::from_rgb(4, 8, 13));
        let size = Vec2::new(
            620.,
            if self.page == 0 && !self.own {
                540.
            } else {
                446.
            },
        )
        .min((screen.size() - Vec2::splat(18.)).max(Vec2::splat(120.)));
        let rect = egui::Rect::from_center_size(screen.center(), size);
        let mut done = false;
        ui.scope_builder(egui::UiBuilder::new().max_rect(rect), |ui| {
            egui::Frame::new()
                .fill(Color32::from_rgb(14, 22, 32))
                .stroke(egui::Stroke::new(1_f32, Color32::from_rgb(41, 63, 79)))
                .corner_radius(22)
                .inner_margin(26)
                .show(ui, |ui| {
                    ui.set_width(size.x - 54.);
                    egui::ScrollArea::vertical()
                        .max_height(size.y - 54.)
                        .show(ui, |ui| {
                            ui.set_min_width(ui.available_width());
                            ui.horizontal(|ui| {
                                ui.label(
                                    RichText::new("J A R V I S    /    QUICK SETUP")
                                        .size(13.)
                                        .color(cyan)
                                        .strong(),
                                );
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        ui.label(
                                            RichText::new(format!("{}  /  4", self.page + 1))
                                                .color(muted),
                                        );
                                    },
                                );
                            });
                            ui.add_space(12.);
                            ui.add(
                                egui::ProgressBar::new((self.page + 1) as f32 / 4.)
                                    .desired_height(3.)
                                    .fill(cyan),
                            );
                            ui.add_space(24.);
                            ui.label(RichText::new(title).size(28.).strong());
                            ui.add_space(10.);
                            ui.label(RichText::new(body).size(17.).color(muted));
                            ui.add_space(18.);
                            if !sample.is_empty() {
                                ui.label(RichText::new(sample).size(16.).color(cyan));
                            }
                            if self.page == 0 && !self.own {
                                self.models.show(ui);
                            }
                            if self.page == 3 {
                                ui.add_space(12.);
                                ui.checkbox(
                                    &mut self.updates,
                                    "Download verified updates from GitHub automatically",
                                );
                            }
                            if self.error {
                                ui.colored_label(
                                    Color32::LIGHT_RED,
                                    "Could not save your settings. Check your profile folder.",
                                );
                            }
                            ui.add_space(
                                (size.y - 108. - (ui.cursor().min.y - rect.min.y)).max(15.),
                            );
                            ui.horizontal(|ui| {
                                if self.page > 0
                                    && ui
                                        .add_sized([72., 38.], egui::Button::new("Back"))
                                        .clicked()
                                {
                                    self.page -= 1;
                                }
                                if self.page < 3
                                    && ui
                                        .add_sized(
                                            [68., 38.],
                                            egui::Button::new("Skip").frame(false),
                                        )
                                        .clicked()
                                {
                                    done = true;
                                }
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        let label = if self.page == 3 {
                                            "Start JARVIS"
                                        } else {
                                            "Next"
                                        };
                                        if ui
                                            .add_sized(
                                                [130., 40.],
                                                egui::Button::new(
                                                    RichText::new(label)
                                                        .size(16.)
                                                        .strong()
                                                        .color(Color32::from_rgb(4, 15, 20)),
                                                )
                                                .fill(cyan)
                                                .corner_radius(10),
                                            )
                                            .clicked()
                                        {
                                            if self.page == 0 && !self.own {
                                                self.models.show(ui);
                                            }
                                            if self.page == 3 {
                                                done = true;
                                            } else {
                                                self.page += 1;
                                            }
                                        }
                                    },
                                );
                            });
                        });
                });
        });
        if done && self.save().is_err() {
            self.error = true;
            return false;
        }
        done
    }
}

#[test]
fn setup_clicks_on_small_display() {
    use egui::{Event, PointerButton, Pos2, RawInput, Rect, Shape};
    let temp = std::env::temp_dir().join(format!("Jarvis-tour-{}", std::process::id()));
    fs::create_dir(&temp).unwrap();
    let mut tour = Tour {
        page: 0,
        own: true,
        updates: false,
        error: false,
        models: ModelChoice::default(),
        profile: temp.join("quick-setup-v4"),
    };
    let ctx = egui::Context::default();
    let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(854., 480.));
    let mut render = |events: Vec<Event>| {
        let mut done = false;
        let output = ctx.run_ui(
            RawInput {
                screen_rect: Some(screen),
                events,
                ..Default::default()
            },
            |ui| {
                done |= tour.show(ui);
            },
        );
        let mut labels = std::collections::HashMap::new();
        for clipped in output.shapes {
            if let Shape::Text(t) = clipped.shape {
                let center = t.pos + t.galley.size() * 0.5;
                if screen.contains(center) && clipped.clip_rect.contains(center) {
                    labels.insert(t.galley.text().to_owned(), center);
                }
            }
        }
        (labels, done)
    };
    let mut click = |label: &str| {
        let (labels, _) = render(vec![]);
        let pos = *labels
            .get(label)
            .unwrap_or_else(|| panic!("Missing {label} in {labels:?}"));
        let button = |pressed| Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        render(vec![Event::PointerMoved(pos), button(true)]);
        render(vec![button(false)]).1
    };
    for label in ["Next", "Back", "Next", "Next", "Next"] {
        assert!(!click(label));
    }
    assert!(click("Start JARVIS"));
    assert_eq!(
        fs::read_to_string(temp.join("online-updates.txt")).unwrap(),
        "off"
    );
    assert_eq!(fs::read_to_string(&tour.profile).unwrap(), "done");
    fs::remove_file(temp.join("online-updates.txt")).unwrap();
    fs::remove_file(&tour.profile).unwrap();
    fs::remove_dir(temp).unwrap();
}

struct ModelChoice {
    tier: crate::model_setup::Tier,
    cuda: bool,
    auto_started: bool,
    job: Option<std::sync::mpsc::Receiver<(String, bool)>>,
    message: String,
}
impl Default for ModelChoice {
    fn default() -> Self {
        Self {
            tier: crate::model_setup::recommended(),
            cuda: std::env::var_os("SystemRoot").is_some_and(|root| {
                std::path::PathBuf::from(root)
                    .join("System32/nvidia-smi.exe")
                    .is_file()
            }),
            auto_started: false,
            job: None,
            message: String::new(),
        }
    }
}
impl ModelChoice {
    fn start(&mut self, tier: crate::model_setup::Tier, cuda: bool, allow_downloads: bool) {
        let (tx, rx) = std::sync::mpsc::channel();
        self.message = if allow_downloads {
            "Starting model setup…"
        } else {
            "Benchmarking your PC…"
        }
        .into();
        self.job = Some(rx);
        std::thread::spawn(move || {
            let result = crate::model_setup::configure(tier, cuda, allow_downloads, |step| {
                let _ = tx.send((step, false));
            });
            let message = match result {
                Ok(line) => format!("Ready · {line}"),
                Err(error) => format!("Model check failed. {error}"),
            };
            let _ = tx.send((message, true));
        });
    }
    fn show(&mut self, ui: &mut egui::Ui) {
        use crate::model_setup::{self, Tier};
        if !self.auto_started {
            self.auto_started = true;
            let (active, _) = model_setup::active();
            self.tier = active;
            self.start(active, model_setup::cuda_runtime().is_some(), false);
        }
        if let Some(rx) = &self.job {
            loop {
                match rx.try_recv() {
                    Ok((line, done)) => {
                        self.message = line;
                        if done {
                            self.job = None;
                            break;
                        }
                    }
                    Err(std::sync::mpsc::TryRecvError::Empty) => break,
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                        self.job = None;
                        break;
                    }
                }
            }
        }
        let busy = self.job.is_some();
        let recommended = model_setup::recommended();
        ui.add_enabled_ui(!busy, |ui| {
            ui.label(format!("Active: {}", model_setup::active_label()));
            egui::ComboBox::from_id_salt("jarvis-local-model")
                .selected_text(self.tier.label())
                .show_ui(ui, |ui| {
                    for tier in Tier::ALL {
                        let label = if tier == recommended {
                            format!("{} · Suggested", tier.label())
                        } else {
                            tier.label().to_string()
                        };
                        ui.selectable_value(&mut self.tier, tier, label);
                    }
                });
            ui.checkbox(
                &mut self.cuda,
                "Test NVIDIA acceleration, prompt drafting and TurboQuant (+837 MB)",
            );
            if ui.button("Set up selected model").clicked() {
                self.start(self.tier, self.cuda, true);
            }
        });
        if busy {
            ui.spinner();
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(250));
        }
        if !self.message.is_empty() {
            ui.label(&self.message);
        }
    }
}
