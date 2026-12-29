use crate::{
    assistant::Assistant,
    microphone::{Block, Detector, Mic, rms},
    neural_voice::Voice,
    speech::{Apartment, Decoder},
};
use eframe::egui;
use serde_json::{Value, json};
use std::{
    collections::VecDeque,
    io,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
        mpsc::{self, Receiver, Sender},
    },
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
pub struct Service {
    pub events: Receiver<Value>,
    core: Assistant,
    tx: Sender<Message>,
    epoch: Arc<AtomicU64>,
}
enum Message {
    Speak(String),
    Wake(bool),
    Record(bool),
    Stop,
    ClearSnap,
    Exit,
}
impl Service {
    pub fn spawn(ctx: egui::Context) -> io::Result<Self> {
        let (events_tx, events) = mpsc::channel();
        let core = Assistant::new(events_tx, ctx);
        let (tx, rx) = mpsc::channel();
        let epoch = Arc::new(AtomicU64::new(0));
        let audio = core.clone();
        let counter = epoch.clone();
        core.emit("ready", Value::Null);
        thread::Builder::new()
            .name("JARVIS audio".into())
            .spawn(move || {
                if let Err(e) = audio_loop(&audio, rx, counter) {
                    audio.emit(
                        "notice",
                        format!("Voice unavailable. Use F1 for typing. {e}"),
                    )
                }
            })?;
        Ok(Self {
            events,
            core,
            tx,
            epoch,
        })
    }
    pub fn send(&mut self, kind: &str, value: Value) -> io::Result<()> {
        let msg = match kind {
            "submit" => {
                self.core.submit(value.as_str().unwrap_or_default());
                return Ok(());
            }
            "stop" | "new" => {
                self.core.cancel(kind == "new");
                self.epoch.fetch_add(1, Ordering::SeqCst);
                self.core.emit("complete", "");
                Message::Stop
            }
            "speak" | "guide" | "ack" => Message::Speak(
                value
                    .as_str()
                    .unwrap_or_default()
                    .chars()
                    .take(1800)
                    .collect(),
            ),
            "wake" => {
                self.epoch.fetch_add(1, Ordering::SeqCst);
                Message::Wake(value == true)
            }
            "record" => Message::Record(value == true),
            "snap_used" => Message::ClearSnap,
            _ => return Ok(()),
        };
        if self.tx.send(msg).is_err() {
            self.core
                .emit("notice", "Voice is unavailable. Use F1 to type.")
        }
        Ok(())
    }
}
impl Drop for Service {
    fn drop(&mut self) {
        self.core.cancel(false);
        self.epoch.fetch_add(1, Ordering::SeqCst);
        let _ = self.tx.send(Message::Exit);
    }
}
fn wake_text(text: &str) -> Option<&str> {
    let trim = |c: char| c.is_whitespace() || ",.!?:-".contains(c);
    let s = text.trim_matches(trim);
    for wake in [
        "hey jarvis",
        "hello jarvis",
        "hi jarvis",
        "yo jarvis",
        "jarvis",
    ] {
        if s.get(..wake.len())
            .is_some_and(|p| p.eq_ignore_ascii_case(wake))
        {
            let tail = &s[wake.len()..];
            if tail.chars().next().is_none_or(trim) {
                return Some(tail.trim_matches(trim));
            }
        }
    }
    None
}
#[derive(Default)]
struct Capture {
    manual: Option<bool>,
    pending: Vec<i16>,
    prefix: VecDeque<Block>,
    silence: usize,
    voiced: usize,
    detector: Detector,
    heard_wake: bool,
}
impl Capture {
    fn push(&mut self, block: Block, level: f32, threshold: f32) -> bool {
        if self.pending.is_empty() && self.manual.is_none() && level < threshold {
            if self.prefix.len() >= 10 {
                self.prefix.pop_front();
            }
            self.prefix.push_back(block);
            return false;
        }
        for b in self.prefix.drain(..) {
            self.pending.extend(b)
        }
        self.pending.extend(block);
        if level >= threshold {
            self.voiced += 1;
            self.silence = 0
        } else {
            self.silence += 1
        }
        self.pending.len() >= 240000 || self.silence >= if self.voiced == 0 { 125 } else { 10 }
    }
}
fn audio_loop(
    core: &Assistant,
    rx: Receiver<Message>,
    epoch: Arc<AtomicU64>,
) -> crate::speech::Result<()> {
    let _com = Apartment::init()?;
    let voice = Voice::new(core.clone()).ok();
    let decoder = Decoder::new().ok();
    let mut spotter = crate::wake::Spotter::new(&crate::folder().join("Voice")).ok();
    if decoder.is_none() {
        core.emit(
            "notice",
            "Install Windows English speech recognition. Press F1 for text.",
        )
    }
    if voice.is_none() {
        core.emit(
            "notice",
            "Bundled JARVIS voice unavailable. Run System Check.",
        )
    }
    let mut mic = Mic::open().ok();
    if mic.is_none() {
        core.emit(
            "notice",
            "Microphone unavailable. Check Windows permissions or press F1.",
        )
    }
    let mut queue = VecDeque::new();
    let mut wake = true;
    let mut listen = Instant::now();
    let mut echo = Instant::now();
    let mut playing = false;
    let mut take = Capture::default();
    let mut noise = 0.003f32;
    loop {
        let mut force = false;
        while let Ok(msg) = rx.try_recv() {
            match msg {
                Message::Exit => return Ok(()),
                Message::ClearSnap => take.detector.clear_pair(),
                Message::Speak(text) => {
                    if !text.is_empty() {
                        queue.push_back(text);
                    }
                }
                Message::Wake(on) => {
                    wake = on;
                    if let Some(spotter) = &mut spotter {
                        spotter.reset();
                    }
                    if on && mic.is_none() {
                        mic = Mic::open().ok();
                    }
                    listen = Instant::now();
                    take = Capture::default();
                    core.emit("voice_ready", "");
                    core.emit("wake_state", wake);
                }
                Message::Stop => {
                    if let Some(v) = &voice {
                        v.stop();
                    }
                    queue.clear();
                    take = Capture::default();
                    listen = Instant::now();
                    core.emit("voice_ready", "");
                }
                Message::Record(dictate) => {
                    if take.manual.is_some() {
                        force = true;
                        continue;
                    }
                    if mic.is_none() {
                        mic = Mic::open().ok()
                    }
                    if mic.is_none() || decoder.is_none() {
                        core.emit("notice", "Check microphone and English speech settings.");
                        continue;
                    }
                    if let Some(v) = &voice {
                        v.stop();
                    }
                    queue.clear();
                    playing = false;
                    echo = Instant::now();
                    take = Capture::default();
                    take.manual = Some(dictate);
                    core.emit("recording", if dictate { "Dictating" } else { "Listening" });
                }
            }
        }
        if playing && !voice.as_ref().is_some_and(Voice::playing) {
            playing = false;
            echo = Instant::now() + Duration::from_millis(380);
            listen = Instant::now() + Duration::from_secs(8);
            core.emit("spoken", "");
        }
        if !playing
            && take.manual.is_none()
            && let Some(text) = queue.pop_front()
        {
            listen = Instant::now();
            take = Capture::default();
            if let Some(spotter) = &mut spotter {
                spotter.reset();
            }
            playing = voice.as_ref().is_some_and(|v| v.say(&text).is_ok());
        }
        if !wake && take.manual.is_none() {
            mic = None;
        }

        let mut end = force;
        while let Some(pcm) = mic.as_mut().and_then(Mic::read) {
            if playing || Instant::now() < echo || end {
                continue;
            }
            let level = rms(&pcm);
            if wake && take.manual.is_none() {
                let mut clap = false;
                for (i, b) in pcm.chunks_exact(80).enumerate() {
                    let (pair, snap) = take.detector.bin(b);
                    if pair {
                        clap = true;
                        break;
                    }
                    if let Some(age) = snap {
                        let now = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs_f64();
                        core.emit(
                            "snap_sound",
                            now - (age + 5 * (7 - i) as u64) as f64 * 0.001,
                        );
                    }
                }
                if clap {
                    take.pending.clear();
                    take.prefix.clear();
                    take.voiced = 0;
                    take.silence = 0;
                    listen = Instant::now();
                    take.heard_wake = false;
                    core.emit("camera_command", "toggle");
                    continue;
                }
            }
            if decoder.is_none() {
                continue;
            }
            if wake
                && take.manual.is_none()
                && let Some(spotter) = &mut spotter
                && spotter.receive(&pcm)
                && take.pending.len() < 26000
            {
                take.heard_wake = true;
                core.emit("notice", "Listening");
            }
            let threshold = (noise * 1.8).max(0.0025);
            if level < threshold && take.pending.is_empty() {
                noise = 0.97 * noise + 0.03 * level.min(0.012);
            }
            if take.manual.is_some() {
                core.emit(
                    "audio_level",
                    json!(["Microphone", level, [-level], [level]]),
                );
            }
            end = take.push(pcm, level, threshold);
        }
        if end {
            let mut input = std::mem::take(&mut take);
            if input.manual.is_some() {
                core.emit("transcribing", "");
            }
            let serial = epoch.load(Ordering::SeqCst);
            let mut words = String::new();
            if input.voiced >= 2
                && let Some(engine) = &decoder
            {
                let peak = input
                    .pending
                    .iter()
                    .map(|x| x.unsigned_abs())
                    .max()
                    .unwrap_or(1)
                    .max(1);
                let gain = (22500. / peak as f32).clamp(1., 5.);
                for x in &mut input.pending {
                    *x = (*x as f32 * gain) as i16;
                }
                let can_follow_up = Instant::now() <= listen;
                let decoded = if input.manual.is_none() && !can_follow_up && !input.heard_wake {
                    match engine.decode(&input.pending, true) {
                        Ok(phrase) if wake_text(&phrase).is_some() => Ok(phrase),
                        _ => engine.decode(&input.pending, false),
                    }
                } else {
                    engine.decode(&input.pending, false)
                };
                match decoded {
                    Ok(s) => words = s,
                    Err(_) => core.emit(
                        "notice",
                        "Could not decode audio. Check local Windows speech settings.",
                    ),
                }
            }
            if input.manual.is_some() {
                core.emit("voice_ready", "");
            }
            if serial != epoch.load(Ordering::SeqCst) {
                continue;
            }
            if input.heard_wake && wake_text(&words).is_none() {
                listen = Instant::now() + Duration::from_secs(8);
                core.emit("notice", "Listening");
                continue;
            }
            if words.is_empty() {
                continue;
            }
            if input.manual == Some(true) {
                core.emit("dictated", words);
                continue;
            }
            if let Some(cmd) = wake_text(&words) {
                if cmd.is_empty() {
                    listen = Instant::now() + Duration::from_secs(7);
                    core.emit("notice", "Listening");
                    continue;
                }
                words = cmd.to_string();
            } else if input.manual.is_none() && Instant::now() > listen {
                continue;
            }
            listen = Instant::now();
            core.submit(&words);
        }
        thread::sleep(Duration::from_millis(if mic.is_some() { 10 } else { 55 }));
    }
}
#[test]
fn wake_guard() {
    assert_eq!(
        wake_text("Hey Jarvis, track my hand."),
        Some("track my hand")
    );
    assert_eq!(wake_text("Hello Jarvis"), Some(""));
    assert_eq!(wake_text("Tell Jarvis to click"), None);
    assert_eq!(wake_text("Jarvison open calculator"), None);
}
#[test]
fn speech_end() {
    let mut c = Capture::default();
    for _ in 0..5 {
        assert!(!c.push([0; 640], 0.1, 0.008))
    }
    for _ in 0..9 {
        assert!(!c.push([0; 640], 0., 0.008))
    }
    assert!(c.push([0; 640], 0., 0.008));
}

#[test]
fn quiet_wake_capture() {
    let mut capture = Capture::default();
    for _ in 0..10 {
        assert!(!capture.push([0; 640], 0.001, 0.0035));
    }
    for _ in 0..3 {
        assert!(!capture.push([180; 640], 0.0055, 0.0035));
    }
    assert_eq!(capture.voiced, 3);
    assert_eq!(capture.pending.len(), 13 * 640);
    assert_eq!(wake_text("Hey Jarvis"), Some(""));
}
