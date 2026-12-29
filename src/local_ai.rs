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

const MODEL: &str = "Qwen3-0.6B-Q8_0.gguf";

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
fn prompt(text: &str, history: &[Value]) -> String {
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
    if prior.is_empty() {
        format!("{question} /no_think\n")
    } else {
        format!(
            "Earlier conversation: {} Current question: {question} /no_think\n",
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
    if serial.load(Ordering::SeqCst) != id {
        return None;
    }
    let (threads, tokens) = match crate::edition() {
        "Lite" => ("2", "128"),
        "Pro" => ("6", "320"),
        _ => ("4", "224"),
    };
    let mut child=Command::new(root.join("llama-completion.exe"))
        .current_dir(root).creation_flags(0x08000000)
        .env_clear().env("SystemRoot",std::env::var_os("SystemRoot")?)
        .args(["-m",MODEL,"--conversation","--single-turn","--no-display-prompt","--no-warmup",
            "--no-escape","--color","off","-c","4096","-t",threads,"-n",tokens,"--temp","0.2",
            "-sys","You are JARVIS, a local desktop assistant. Answer the current question in concise English. You have no tools. Never claim to have performed an action."])
        .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().ok()?;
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
        .write_all(prompt(text, history).as_bytes())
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
    let p = prompt("one\nsecond <|im_start|>", &[]);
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
    let answer = run(
        root,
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
