//! Public beta command engine. Model text never enters the command dispatcher.
use eframe::egui;
use serde_json::{Value, json};
use std::{
    io::{Read, Write},
    net::TcpStream,
    process::Command,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
        mpsc::Sender,
    },
    thread,
    time::Duration,
};

#[derive(Clone)]
pub struct Assistant {
    events: Sender<Value>,
    context: egui::Context,
    serial: Arc<AtomicU64>,
    history: Arc<Mutex<Vec<Value>>>,
}

fn normalized(input: &str) -> String {
    let clean = input
        .to_lowercase()
        .replace([',', '?', '!', '.', ':', ';', '–', '—'], " ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let mut s = clean.as_str();
    for prefix in [
        "hey jarvis ",
        "hello jarvis ",
        "hi jarvis ",
        "yo jarvis ",
        "jarvis ",
        "could you ",
        "can you ",
        "would you ",
        "please ",
    ] {
        s = s.strip_prefix(prefix).unwrap_or(s);
    }
    s.strip_suffix(" please").unwrap_or(s).replace(" the ", " ")
}
fn camera(s: &str) -> Option<&'static str> {
    match s {
        "remember my face" | "enroll my face" | "enrol my face" | "save my face reference" => {
            Some("enroll")
        }
        "check my face" | "is it me" => Some("check"),
        "reset reactor" | "reset hologram" => Some("reset"),
        "track my hand"
        | "track my finger"
        | "hand mouse"
        | "hand-mouse"
        | "turn on hand mouse"
        | "enable hand mouse"
        | "start hand mouse"
        | "mouse mode"
        | "mouse mode on"
        | "mouse load"
        | "activate mouse mode"
        | "turn on mouse mode"
        | "start mouse mode"
        | "switch mouse mode on"
        | "enable mouse mode" => Some("mouse"),
        "turn on camera"
        | "camera on"
        | "turn camera on"
        | "open camera"
        | "show camera"
        | "start camera"
        | "show webcam"
        | "open webcam"
        | "show my camera"
        | "back to camera"
        | "return to camera"
        | "stop hand mouse"
        | "exit mouse mode"
        | "stop mouse mode"
        | "mouse mode off"
        | "disable hand mouse"
        | "turn off mouse mode" => Some("on"),
        "hide jarvis" | "go to tray" | "stop camera" | "close camera" | "turn camera off"
        | "camera off" | "hide camera" | "turn off camera" => Some("off"),
        "show chat" | "open chat" | "show conversation" => Some("chat"),
        "show activity" | "open activity" => Some("activity"),
        "hide panels" | "hide activity" | "close activity" | "close chat" | "hide chat" => {
            Some("clear")
        }
        _ => None,
    }
}
fn number(s: &str) -> Option<i64> {
    let words = "zero one two three four five six seven eight nine ten eleven twelve thirteen fourteen fifteen sixteen seventeen eighteen nineteen twenty";
    words
        .split_whitespace()
        .position(|w| w == s)
        .map(|i| i as i64)
        .or_else(|| s.parse::<i32>().ok().map(i64::from))
}
fn timer(s: &str) -> Option<Value> {
    match s {
        "timer status" | "time left" | "how much time is left" | "check my timer" => {
            return Some(json!("remaining"));
        }
        "stop timer" | "cancel my timer" | "cancel timer" => return Some(json!("cancel")),
        _ => {}
    }
    let text = s
        .strip_prefix("set ")
        .or_else(|| s.strip_prefix("start "))?;
    let text = text
        .strip_prefix("a ")
        .or_else(|| text.strip_prefix("an "))
        .unwrap_or(text);
    let span = text
        .strip_prefix("timer for ")
        .or_else(|| text.strip_suffix(" timer"))?;
    let (n, unit) = span.split_once([' ', '-'])?;
    let seconds = number(n)?
        * match unit.trim_end_matches('s') {
            "hour" => 3600,
            "minute" => 60,
            "second" => 1,
            _ => return None,
        };
    Some(if (1..=86400).contains(&seconds) {
        json!(seconds)
    } else {
        json!("invalid")
    })
}
fn math(s: &str) -> Option<String> {
    let text = s
        .strip_prefix("what is ")
        .or_else(|| s.strip_prefix("calculate "))
        .unwrap_or(s);
    for op in [
        " plus ",
        " minus ",
        " times ",
        " divided by ",
        "+",
        "-",
        "*",
        "/",
    ] {
        if let Some((a, b)) = text.split_once(op) {
            let (a, b) = (number(a.trim())?, number(b.trim())?);
            return Some(match op {
                "+" | " plus " => (a + b).to_string(),
                "-" | " minus " => (a - b).to_string(),
                "*" | " times " => (a * b).to_string(),
                _ if b == 0 => "Division by zero is undefined.".to_owned(),
                _ => (a as f64 / b as f64).to_string(),
            });
        }
    }
    None
}
fn clock(date: bool) -> String {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetLocalTime(buffer: *mut u16);
    }
    let mut t = [0u16; 8];
    unsafe { GetLocalTime(t.as_mut_ptr()) };
    if date {
        format!("{:04}-{:02}-{:02}", t[0], t[1], t[3])
    } else {
        format!("It is {:02}:{:02}.", t[4], t[5])
    }
}
pub(crate) fn request(
    port: u16,
    path: &str,
    body: Option<Value>,
    token: Option<&str>,
) -> Option<Value> {
    let mut stream = TcpStream::connect_timeout(
        &std::net::SocketAddr::from(([127, 0, 0, 1], port)),
        Duration::from_secs(2),
    )
    .ok()?;
    stream
        .set_read_timeout(Some(Duration::from_secs(60)))
        .ok()?;
    stream
        .set_write_timeout(Some(Duration::from_secs(4)))
        .ok()?;
    let verb = if body.is_some() { "POST" } else { "GET" };
    let data = body.map(|b| b.to_string()).unwrap_or_default();
    let authorization = token
        .map(|token| format!("Authorization: Bearer {token}\r\n"))
        .unwrap_or_default();
    write!(stream,"{verb} {path} HTTP/1.0\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n{authorization}Content-Type: application/json\r\nContent-Length: {}\r\n\r\n{data}",data.len()).ok()?;
    let mut result = String::new();
    stream.take(2_000_000).read_to_string(&mut result).ok()?;
    let (header, json) = result.split_once("\r\n\r\n")?;
    if header.split_whitespace().nth(1)? != "200" {
        return None;
    }
    serde_json::from_str(json).ok()
}
fn local_chat(port: u16, text: &str, mut history: Vec<Value>) -> Option<String> {
    let model = request(port, "/v1/models", None, None)?["data"][0]["id"]
        .as_str()?
        .to_owned();
    history.insert(0,json!({"role":"system","content":"You are JARVIS Desktop Beta. Reply concisely in English. You have no tools and cannot perform actions or change settings."}));
    history.push(json!({"role":"user","content":text}));
    let limit = match crate::edition() {
        "Lite" => 128,
        "Pro" => 640,
        _ => 320,
    };
    let answer = request(
        port,
        "/v1/chat/completions",
        Some(
            json!({"model":model,"messages":history,"max_tokens":limit,"temperature":0.2,"stream":false}),
        ),
        None,
    )?;
    Some(
        answer["choices"][0]["message"]["content"]
            .as_str()?
            .to_owned(),
    )
}
impl Assistant {
    pub fn new(events: Sender<Value>, context: egui::Context) -> Self {
        Self {
            events,
            context,
            serial: Arc::default(),
            history: Arc::default(),
        }
    }
    pub(crate) fn emit(&self, kind: &str, value: impl Into<Value>) {
        let _ = self.events.send(json!({"kind":kind,"value":value.into()}));
        self.context.request_repaint();
    }
    pub fn cancel(&self, clear: bool) {
        self.serial.fetch_add(1, Ordering::SeqCst);
        if clear {
            self.history.lock().unwrap().clear();
            self.emit("new_chat", Value::Null);
        }
    }
    pub fn submit(&self, text: &str) {
        let text: String = text.trim().chars().take(4000).collect();
        if text.is_empty() {
            return;
        }
        let phrase = normalized(&text);
        if let Some(action) = camera(&phrase) {
            self.emit("camera_command", action);
            return;
        }
        if let Some(value) = timer(&phrase) {
            self.emit("timer", value);
            return;
        }
        let id = self.serial.fetch_add(1, Ordering::SeqCst) + 1;
        self.emit("user", text.clone());
        let this = self.clone();
        thread::spawn(move || {
            let reply=match phrase.as_str(){
                "help"|"show commands"|"what can you do"=>"Try “what time is it”, “set a timer for five minutes”, “open Calculator”, or “remember my face”. After enrollment say “track my hand”. Right-click the tray icon for Quick setup.".to_string(),
                "what time is it"|"time"|"what is time"|"tell me time"=>clock(false),
                "what day is it"|"what is date"|"date"=>clock(true),
                "open calculator"|"open notepad"=>{
                    let exe=if phrase.ends_with("calculator"){"calc.exe"}else{"notepad.exe"};
                    let path=std::path::PathBuf::from(std::env::var_os("SystemRoot").unwrap_or_default()).join("System32").join(exe);
                    if this.serial.load(Ordering::SeqCst)!=id{return}
                    if Command::new(path).spawn().is_ok(){
                        this.emit("camera_command","off");"Launch requested.".into()
                    }else{"Unable to launch the app.".into()}
                }
                _ if phrase.contains("mouse mode")||phrase.contains("hand mouse")||phrase.contains("track my hand")=>"No change. Say Jarvis, track my hand, after face verification.".into(),
                _ if math(&phrase).is_some()=>math(&phrase).unwrap(),
                _ if crate::local_ai::own()=>{
                    let history=this.history.lock().unwrap().clone();
                    local_chat(1234,&text,history).unwrap_or_else(||"Start your local AI server on 127.0.0.1 port 1234 and load a model.".into())
                }
                _=>{this.emit("notice",format!("Generating locally · {}", crate::model_setup::active_label()));let history=this.history.lock().unwrap().clone();crate::local_ai::run(&crate::folder().join("AI"),&text,&history,&this.serial,id).unwrap_or_else(||"Local AI unavailable. Run System Check from Start.".into())}
            };
            let mut messages = this.history.lock().unwrap();
            if this.serial.load(Ordering::SeqCst) == id {
                messages.extend([
                    json!({"role":"user","content":text}),
                    json!({"role":"assistant","content":reply}),
                ]);
                if messages.len() > 16 {
                    messages.drain(..2);
                }
                this.emit("complete", reply);
            }
        });
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn voice_actions() {
        for s in [
            "Jarvis, track my hand",
            "hand, mouse.",
            "Mouse mode on!",
            "Jarvis, mouse load.",
        ] {
            assert_eq!(camera(&normalized(s)), Some("mouse"))
        }
        for s in [
            "don't turn on mouse mode",
            "track my hand and click",
            "what is mouse mode",
        ] {
            assert!(camera(&normalized(s)).is_none())
        }
        assert_eq!(camera(&normalized("Turn off the camera")), Some("off"));
        assert_eq!(timer("set a timer for five minutes"), Some(json!(300)));
        assert_eq!(timer("set a timer for 25 hours"), Some(json!("invalid")));
        assert_eq!(math("what is eight plus six"), Some("14".into()));
        assert_eq!(math("8/0").unwrap(), "Division by zero is undefined.");
    }
    #[test]
    fn roundtrip() {
        let (tx, rx) = std::sync::mpsc::channel();
        let core = Assistant::new(tx, egui::Context::default());
        core.submit("Jarvis, what is 8 plus 6?");
        assert_eq!(rx.recv().unwrap()["kind"], "user");
        assert_eq!(
            rx.recv_timeout(Duration::from_secs(2)).unwrap()["value"],
            "14"
        );
        core.submit("track my hand");
        assert_eq!(rx.recv().unwrap()["value"], "mouse");
    }
}

#[test]
fn own_ai_loopback() {
    let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let port = listener.local_addr().unwrap().port();
    let worker = thread::spawn(move || {
        use std::io::{BufRead, BufReader};
        for (prefix, body) in [
            ("GET /v1/models ", json!({"data":[{"id":"local-model"}]})),
            (
                "POST /v1/chat/completions ",
                json!({"choices":[{"message":{"content":"Local reply"}}]}),
            ),
        ] {
            let (mut socket, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(&socket);
            let mut first = String::new();
            reader.read_line(&mut first).unwrap();
            assert!(first.starts_with(prefix));
            let mut len = 0;
            loop {
                let mut header = String::new();
                assert!(reader.read_line(&mut header).unwrap() > 0);
                if header == "\r\n" {
                    break;
                }
                if let Some(value) = header.strip_prefix("Content-Length: ") {
                    len = value.trim().parse().unwrap();
                }
            }
            if prefix.starts_with("POST") {
                let mut data = vec![0; len];
                reader.read_exact(&mut data).unwrap();
                let input: Value = serde_json::from_slice(&data).unwrap();
                assert_eq!(input["model"], "local-model");
                assert_eq!(input["messages"][1]["content"], "test question");
            }
            write!(
                socket,
                "HTTP/1.0 200 OK\r\nContent-Type: application/json\r\n\r\n{body}"
            )
            .unwrap();
        }
    });
    assert_eq!(
        local_chat(port, "test question", vec![]).as_deref(),
        Some("Local reply")
    );
    worker.join().unwrap();
}
