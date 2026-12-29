//! Run the packaged llama.cpp build only for the lifetime of a question.
//! No listening port, prompt files or conversation data in process arguments.
use serde_json::Value;
use std::{
    io::{Read, Write},
    os::windows::process::CommandExt,
    path::Path,
    process::{Command, Stdio},
    sync::atomic::{AtomicU64, Ordering},
    thread,
    time::{Duration, Instant},
};

use crate::model_setup::{self, Engine, Tier};

pub fn own() -> bool {
    std::fs::read_to_string(crate::folder().join("chat.txt")).is_ok_and(|s| s.trim() == "on")
}

fn single_line(text: &str, max_bytes: usize) -> String {
    let mut s = text
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .replace(['\0', '\u{1b}'], " ")
        .replace("<|", "< |");
    s.truncate(s.floor_char_boundary(max_bytes));
    s
}
fn prompt(text: &str, history: &[Value], tier: Tier) -> String {
    let mut prior = Vec::new();
    let mut left = 1200;
    for m in history.iter().rev().take(6) {
        let line = format!(
            "{}: {} ",
            m["role"].as_str().unwrap_or("user"),
            single_line(m["content"].as_str().unwrap_or(""), 500)
        );
        if line.len() > left {
            break;
        }
        left -= line.len();
        prior.push(line);
    }
    prior.reverse();
    let question = single_line(text, 2100);
    let hint = if matches!(tier, Tier::Lite | Tier::Qwen4 | Tier::Qwen8) {
        " /no_think"
    } else {
        ""
    };
    if prior.is_empty() {
        format!("{question}{hint}\n")
    } else {
        format!(
            "Earlier conversation: {} Current question: {question}{hint}\n",
            prior.concat()
        )
    }
}
fn clean(raw: &str) -> Option<String> {
    let mut s = raw.trim().trim_start_matches('>').trim();
    if s.starts_with("<think>") {
        s = s.split_once("</think>")?.1.trim();
    }
    let s = s.trim_end_matches("[end of text]").trim();
    (!s.is_empty()).then(|| s.to_owned())
}
pub fn run(
    root: &Path,
    text: &str,
    history: &[Value],
    serial: &AtomicU64,
    id: u64,
) -> Option<String> {
    let (tier, engine) = model_setup::active();
    run_variant(root, tier, engine, text, history, serial, id).or_else(|| {
        if matches!(engine, Engine::Cpu) {
            None
        } else {
            run_variant(root, tier, Engine::Cpu, text, history, serial, id)
        }
    })
}
pub fn run_variant(
    root: &Path,
    tier: Tier,
    engine: Engine,
    text: &str,
    history: &[Value],
    serial: &AtomicU64,
    id: u64,
) -> Option<String> {
    if serial.load(Ordering::SeqCst) != id {
        return None;
    }
    let (threads, tokens) = match crate::edition() {
        "Lite" => ("2", "128"),
        "Pro" => ("6", "192"),
        _ => ("4", "160"),
    };
    let cpu = matches!(engine, Engine::Cpu);
    let executable = if cpu {
        root.join("llama-completion.exe")
    } else {
        model_setup::cuda_runtime()?
    };
    if matches!(engine, Engine::Draft | Engine::TurboDraft) {
        return draft_answer(
            &executable,
            root,
            tier,
            engine,
            prompt(text, history, tier),
            serial,
            id,
        );
    }
    let mut command = Command::new(&executable);
    command.current_dir(executable.parent()?).creation_flags(0x08000000)
        .env_clear().env("SystemRoot", std::env::var_os("SystemRoot")?)
        .arg("-m").arg(tier.path(root))
        .args(["--conversation","--single-turn","--no-display-prompt","--no-warmup",
            "--no-escape","--color","off","-c","4096","-t",threads,"-n",tokens,"--temp","0.2",
            "-ngl", if cpu {"0"} else {"99"},
            "-sys","You are JARVIS, a local desktop assistant. Answer the current question in concise English. Prefer one to three sentences. You have no tools. Never claim to have performed an action."]);
    if matches!(engine, Engine::Turbo | Engine::TurboDraft) {
        command.args([
            "-fa",
            "on",
            "--cache-type-k",
            "q8_0",
            "--cache-type-v",
            "turbo3",
        ]);
    }
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let mut stdout = child.stdout.take()?;
    let reader = thread::spawn(move || {
        let mut bytes = Vec::new();
        stdout.read_to_end(&mut bytes).ok()?;
        clean(&String::from_utf8_lossy(&bytes))
    });
    let started = Instant::now();
    let sent = child
        .stdin
        .take()?
        .write_all(prompt(text, history, tier).as_bytes())
        .is_ok();
    loop {
        if !sent
            || started.elapsed() > Duration::from_secs(90)
            || serial.load(Ordering::SeqCst) != id
        {
            let _ = child.kill();
            let _ = child.wait();
            return None;
        }
        if let Some(status) = child.try_wait().ok()? {
            return if status.success() {
                reader.join().ok()?
            } else {
                None
            };
        }
        thread::sleep(Duration::from_millis(35));
    }
}

#[test]
fn raw_completion_is_safe_for_speech() {
    assert_eq!(
        clean("> <think>\n\n</think>\n\nParis. [end of text]\r\n").as_deref(),
        Some("Paris.")
    );
    assert!(clean("> <think>unfinished").is_none());
    let p = prompt("one\nsecond <|im_start|>", &[], Tier::Lite);
    assert_eq!(p.lines().count(), 1);
    assert!(!p.contains("<|"));
}
#[test]
#[ignore = "uses the packaged local CPU model"]
fn packaged_answer() {
    let root = std::env::var_os("TEST_AI").unwrap();
    let answer = run(
        Path::new(&root),
        "What is the capital of France?",
        &[],
        &AtomicU64::new(0),
        0,
    )
    .unwrap();
    println!("{answer}");
    assert!(answer.contains("Paris") && !answer.contains("<think>"));
    assert!(run(Path::new(&root), "cancel", &[], &AtomicU64::new(1), 0).is_none());
}

pub fn probe(root: &Path) -> crate::speech::Result<()> {
    let answer = run_variant(
        root,
        Tier::Lite,
        Engine::Cpu,
        "What is the capital of France?",
        &[],
        &AtomicU64::new(0),
        0,
    )
    .ok_or("Bundled Qwen3 did not generate a reply")?;
    if !answer.to_lowercase().contains("paris") {
        return Err("Bundled Qwen3 returned an unexpected diagnostic answer".into());
    }
    Ok(())
}

fn draft_answer(
    executable: &Path,
    assets: &Path,
    tier: Tier,
    engine: Engine,
    text: String,
    serial: &AtomicU64,
    id: u64,
) -> Option<String> {
    // Limit this process to one authenticated loopback session and reap it
    // on completion, timeout, cancellation or startup failure.
    struct Running(std::process::Child);
    impl Drop for Running {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
    let socket = std::net::TcpListener::bind(("127.0.0.1", 0)).ok()?;
    let port = socket.local_addr().ok()?.port();
    let token = format!("{:?}", unsafe {
        windows::Win32::System::Com::CoCreateGuid().ok()?
    });
    let mut command = Command::new(executable.with_file_name("llama-server.exe"));
    command
        .current_dir(executable.parent()?)
        .creation_flags(0x08000000)
        .env_clear()
        .env("SystemRoot", std::env::var_os("SystemRoot")?)
        .args([
            "--host",
            "127.0.0.1",
            "--port",
            &port.to_string(),
            "--api-key",
            &token,
            "--parallel",
            "1",
            "-c",
            "4096",
            "-ngl",
            "99",
            "--spec-ngram-simple-size-n",
            "6",
            "--spec-type",
            "ngram-simple",
            "--no-warmup",
        ])
        .arg("-m")
        .arg(tier.path(assets))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    if matches!(engine, Engine::TurboDraft) {
        command.args([
            "-fa",
            "on",
            "--cache-type-k",
            "q8_0",
            "--cache-type-v",
            "turbo3",
        ]);
    }
    drop(socket);
    let mut process = Running(command.spawn().ok()?);
    let start = Instant::now();
    loop {
        if serial.load(Ordering::SeqCst) != id
            || start.elapsed() > Duration::from_secs(40)
            || process.0.try_wait().ok()?.is_some()
        {
            return None;
        }
        if crate::assistant::request(port, "/health", None, Some(&token)).is_some() {
            break;
        }
        thread::sleep(Duration::from_millis(200));
    }
    let (sender, receiver) = std::sync::mpsc::channel();
    thread::spawn(move || {
        let body = serde_json::json!({"messages":[
            {"role":"system","content":"You are JARVIS, a local desktop assistant. Answer concisely in English. You have no tools."},
            {"role":"user","content":text}
        ],"chat_template_kwargs":{"enable_thinking":false},"temperature":0.2,"max_tokens":256,"stream":false});
        let answer =
            crate::assistant::request(port, "/v1/chat/completions", Some(body), Some(&token))
                .and_then(|v| clean(v["choices"][0]["message"]["content"].as_str()?));
        let _ = sender.send(answer);
    });
    while serial.load(Ordering::SeqCst) == id && start.elapsed() < Duration::from_secs(90) {
        match receiver.recv_timeout(Duration::from_millis(50)) {
            Ok(result) => return result,
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => return None,
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
        }
    }
    None
}
