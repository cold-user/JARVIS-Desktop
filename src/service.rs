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
    ReloadMic,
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
            "reload_mic" => Message::ReloadMic,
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
    let separator = |c: char| c.is_whitespace() || ",.!?:-—‘’“”".contains(c);
    fn split(text: &str, separator: impl Fn(char) -> bool + Copy) -> (&str, &str) {
        let text = text.trim_start_matches(separator);
        let boundary = text.find(separator).unwrap_or(text.len());
        (
            &text[..boundary],
            text[boundary..].trim_start_matches(separator),
        )
    }
    let (first, rest) = split(text, separator);
    if first.eq_ignore_ascii_case("jarvis") {
        return Some(rest.trim_end_matches(separator));
    }
    if ["hey", "hello", "hi", "yo"]
        .iter()
        .any(|greeting| first.eq_ignore_ascii_case(greeting))
    {
        let (name, command) = split(rest, separator);
        if name.eq_ignore_ascii_case("jarvis") {
            return Some(command.trim_end_matches(separator));
        }
    }
    None
}

fn trace_voice(message: impl std::fmt::Display) {
    use std::io::Write;
    if std::env::var_os("JARVIS_VOICE_TRACE").as_deref() != Some(std::ffi::OsStr::new("1")) {
        return;
    }
    let trace = crate::desktop::view_request_path().with_file_name("voice-trace.txt");
    if let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(trace)
    {
        let _ = writeln!(file, "{message}");
    }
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
            if self.prefix.len() >= 18 {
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
        self.pending.len() >= 240000
            || self.silence
                >= if self.voiced == 0 {
                    125
                } else if self.heard_wake || self.manual.is_some() {
                    10
                } else {
                    13
                }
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
    let english = crate::english_asr::Whisper::new(&crate::folder().join("Voice")).ok();
    trace_voice(format_args!(
        "input={} whisper={} sapi={}",
        crate::microphone::selection(),
        english.is_some(),
        decoder.is_some()
    ));
    let mut spotter = crate::wake::Spotter::new(&crate::folder().join("Voice")).ok();
    if decoder.is_none() && english.is_none() {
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
    let mut noise = 0.0015f32;
    loop {
        let mut force = false;
        while let Ok(msg) = rx.try_recv() {
            match msg {
                Message::Exit => return Ok(()),
                Message::ClearSnap => take.detector.clear_pair(),
                Message::ReloadMic => {
                    mic = None;
                    if wake {
                        mic = Mic::open().ok();
                        if mic.is_none() {
                            core.emit(
                                "notice",
                                "Microphone unavailable. Choose another input in Quick Setup.",
                            );
                        }
                    }
                    if let Some(spotter) = &mut spotter {
                        spotter.reset();
                    }
                    take = Capture::default();
                    listen = Instant::now();
                    noise = 0.0015;
                }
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
                    if mic.is_none() || (decoder.is_none() && english.is_none()) {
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
            if level > 0.0007 || take.manual.is_some() {
                let (low, high): (Vec<_>, Vec<_>) = pcm
                    .chunks_exact(80)
                    .map(|samples| {
                        let min = samples.iter().copied().min().unwrap_or(0);
                        let max = samples.iter().copied().max().unwrap_or(0);
                        (f32::from(min) / 32768., f32::from(max) / 32768.)
                    })
                    .unzip();
                core.emit("audio_level", json!(["Microphone", level, low, high]));
            }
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
            if decoder.is_none() && english.is_none() {
                continue;
            }
            if wake
                && take.manual.is_none()
                && let Some(spotter) = &mut spotter
                && spotter.receive(&crate::wake::normalized_block(&pcm, level))
                && take.pending.len() < 26000
            {
                take.heard_wake = true;
                core.emit("notice", "Listening");
            }
            let start_threshold = (noise * 1.8).clamp(0.0015, 0.006);
            let threshold = if take.pending.is_empty() {
                start_threshold
            } else {
                (start_threshold * 0.55).max(0.0012)
            };
            if level < threshold && take.pending.is_empty() {
                noise = 0.97 * noise + 0.03 * level.min(0.0033);
            }
            end = take.push(pcm, level, threshold);
            if end {
                break;
            }
        }
        if end {
            let mut input = std::mem::take(&mut take);
            let capture_started = Instant::now();
            if input.manual.is_some() {
                core.emit("transcribing", "");
            }
            let serial = epoch.load(Ordering::SeqCst);
            let mut words = String::new();
            if input.voiced >= 2 {
                let peak = input
                    .pending
                    .iter()
                    .map(|x| x.unsigned_abs())
                    .max()
                    .unwrap_or(1)
                    .max(1);
                let gain = (22500. / peak as f32).clamp(1., 12.);
                for x in &mut input.pending {
                    *x = (*x as f32 * gain) as i16;
                }
                let can_follow_up = Instant::now() <= listen;
                let decode_windows = || -> crate::speech::Result<String> {
                    let engine = decoder.as_ref().ok_or("Windows recognizer unavailable")?;
                    if input.manual.is_none() && !can_follow_up {
                        if let Ok(phrase) = engine.decode(&input.pending, true)
                            && wake_text(&phrase).is_some()
                        {
                            return Ok(phrase);
                        }
                    }
                    engine.decode(&input.pending, false)
                };
                let decoded = if let Some(whisper) = &english {
                    whisper
                        .transcribe(&input.pending)
                        .or_else(|_| decode_windows())
                } else {
                    decode_windows()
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
            trace_voice(format_args!(
                "capture_ms={} voiced_blocks={} rms={:.4} noise={:.4} neural_wake={} words={} contains_name={} matched_prefix={} command_detected={} decode_ms={}",
                input.pending.len() / 16,
                input.voiced,
                rms(&input.pending),
                noise,
                input.heard_wake,
                words.split_whitespace().count(),
                words.to_ascii_lowercase().contains("jarvis"),
                wake_text(&words).is_some(),
                wake_text(&words).is_some_and(|s| !s.is_empty()),
                capture_started.elapsed().as_millis()
            ));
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
            trace_voice("command submitted");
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
    assert_eq!(
        wake_text("Hey, Jarvis. What time is it?"),
        Some("What time is it")
    );
    assert_eq!(wake_text("Tell me, hey Jarvis"), None);
    assert_eq!(wake_text("Tell Jarvis to click"), None);
    assert_eq!(wake_text("Jarvison open calculator"), None);
}
#[test]
fn speech_end() {
    let mut c = Capture::default();
    for _ in 0..5 {
        assert!(!c.push([0; 640], 0.1, 0.008))
    }
    for _ in 0..12 {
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
