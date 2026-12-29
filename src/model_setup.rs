use std::{
    fs,
    path::{Path, PathBuf},
    sync::atomic::AtomicU64,
    time::{Duration, Instant},
};

use crate::update::{curl, digest};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Tier {
    Lite,
    Standard,
    Pro,
}
impl Tier {
    pub const ALL: [Self; 3] = [Self::Lite, Self::Standard, Self::Pro];
    pub fn label(self) -> &'static str {
        match self {
            Self::Lite => "Lite · Qwen3 0.6B · 640 MB",
            Self::Standard => "Standard · Qwen3 4B · 2.5 GB",
            Self::Pro => "Pro · Qwen3 8B · 5.0 GB",
        }
    }
    fn key(self) -> &'static str {
        match self {
            Self::Lite => "lite",
            Self::Standard => "standard",
            Self::Pro => "pro",
        }
    }
    fn file(self) -> &'static str {
        match self {
            Self::Lite => "Qwen3-0.6B-Q8_0.gguf",
            Self::Standard => "Qwen3-4B-Q4_K_M.gguf",
            Self::Pro => "Qwen3-8B-Q4_K_M.gguf",
        }
    }
    fn remote(self) -> Option<(&'static str, &'static str, u64)> {
        match self {
            Self::Lite => None,
            Self::Standard => Some((
                "https://huggingface.co/Qwen/Qwen3-4B-GGUF/resolve/bc640142c66e1fdd12af0bd68f40445458f3869b/Qwen3-4B-Q4_K_M.gguf",
                "7485fe6f11af29433bc51cab58009521f205840f5b4ae3a32fa7f92e8534fdf5",
                2497280256,
            )),
            Self::Pro => Some((
                "https://huggingface.co/Qwen/Qwen3-8B-GGUF/resolve/7c41481f57cb95916b40956ab2f0b139b296d974/Qwen3-8B-Q4_K_M.gguf",
                "d98cdcbd03e17ce47681435b5150e34c1417f50b5c0019dd560e4882c5745785",
                5027783488,
            )),
        }
    }
    pub fn path(self, assets: &Path) -> PathBuf {
        if self == Self::Lite {
            assets.join(self.file())
        } else {
            cache().join(self.file())
        }
    }
}

#[derive(Clone, Copy)]
pub enum Engine {
    Cpu,
    Cuda,
    Turbo,
    Draft,
    TurboDraft,
}
impl Engine {
    pub fn label(self) -> &'static str {
        match self {
            Self::Cpu => "CPU",
            Self::Cuda => "CUDA",
            Self::Turbo => "CUDA + TurboQuant",
            Self::Draft => "CUDA + draft model",
            Self::TurboDraft => "CUDA + TurboQuant + draft model",
        }
    }
}
pub fn cache() -> PathBuf {
    crate::desktop::view_request_path().with_file_name("Models")
}
fn selection() -> PathBuf {
    cache().join("selected.txt")
}
pub fn active() -> (Tier, Engine) {
    let source = fs::read_to_string(selection()).unwrap_or_default();
    let mut fields = source.lines();
    let tier = match fields.next() {
        Some("standard") => Tier::Standard,
        Some("pro") => Tier::Pro,
        _ => Tier::Lite,
    };
    let engine = match fields.next() {
        Some("cuda") => Engine::Cuda,
        Some("turbo") => Engine::Turbo,
        Some("draft") => Engine::Draft,
        Some("turbo-draft") => Engine::TurboDraft,
        _ => Engine::Cpu,
    };
    (tier, engine)
}
pub fn active_label() -> String {
    let (tier, engine) = active();
    format!("{} · {}", tier.label(), engine.label())
}
pub fn recommended() -> Tier {
    match crate::edition() {
        "Pro" => Tier::Pro,
        "Standard" => Tier::Standard,
        _ => Tier::Lite,
    }
}

fn get(url: &str, hash: &str, bytes: u64, dest: &Path) -> Result<()> {
    if fs::metadata(dest).is_ok_and(|m| m.len() == bytes)
        && digest(dest).is_ok_and(|actual| actual == hash)
    {
        return Ok(());
    }
    let temporary = dest.with_extension("download");
    let result = (|| -> Result<()> {
        curl(url, "7200", &bytes.to_string(), Some(&temporary))?;
        if fs::metadata(&temporary)?.len() != bytes || digest(&temporary)? != hash {
            return Err("Download checksum mismatch".into());
        }
        fs::rename(&temporary, dest)?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(temporary);
    }
    result
}

fn find_runtime(root: &Path, depth: u8) -> Option<PathBuf> {
    let direct = root.join("llama-completion.exe");
    if direct.is_file() {
        return Some(direct);
    }
    if depth == 0 {
        return None;
    }
    fs::read_dir(root)
        .ok()?
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .find_map(|e| find_runtime(&e.path(), depth - 1))
}
pub fn cuda_runtime() -> Option<PathBuf> {
    find_runtime(&cache().join("TurboQuant-v0.4.0"), 3)
}
fn install_cuda() -> Result<()> {
    if cuda_runtime().is_some() {
        return Ok(());
    }
    let archive = cache().join("TurboQuant-v0.4.0.zip");
    get(
        "https://github.com/TheTom/llama-cpp-turboquant/releases/download/tqp-v0.4.0/turboquant-plus-tqp-v0.4.0-windows-x64-cuda12.4.zip",
        "033c0a2ce4d876bd1f4c840f1c6eef9a3a55f6af54e20f61bde59e7b2181e6d7",
        837120505,
        &archive,
    )?;
    let dir = cache().join("TurboQuant-v0.4.0");
    fs::create_dir_all(&dir)?;
    use std::os::windows::process::CommandExt;
    let tar = PathBuf::from(std::env::var_os("SystemRoot").ok_or("Missing Windows folder")?)
        .join("System32/tar.exe");
    let status = std::process::Command::new(tar)
        .creation_flags(0x08000000)
        .args(["-xf"])
        .arg(&archive)
        .arg("-C")
        .arg(&dir)
        .status()?;
    if !status.success() || cuda_runtime().is_none() {
        return Err("CUDA runtime extraction failed".into());
    }
    let _ = fs::remove_file(archive);
    Ok(())
}
pub fn configure(
    tier: Tier,
    cuda: bool,
    allow_downloads: bool,
    report: impl Fn(String),
) -> Result<String> {
    let root = cache();
    fs::create_dir_all(&root)?;
    // The setup screen can be reopened while an earlier job is working.
    static SETUP: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _guard = SETUP
        .try_lock()
        .map_err(|_| "Model setup is already running")?;
    let assets = crate::folder().join("AI");
    let path = tier.path(&assets);
    if allow_downloads && let Some((url, hash, bytes)) = tier.remote() {
        report(format!("Downloading or verifying {}…", tier.label()));
        get(url, hash, bytes, &path)?;
    }
    if !path.is_file() {
        return Err("Model is missing".into());
    }
    let options: &[Engine] = if cuda && (allow_downloads || cuda_runtime().is_some()) {
        report("Downloading or checking CUDA acceleration…".into());
        if let Err(error) = install_cuda() {
            report(format!("CUDA unavailable. Testing CPU instead. {error}"));
            &[Engine::Cpu]
        } else if tier == Tier::Lite {
            &[Engine::Cuda, Engine::Turbo, Engine::Cpu]
        } else {
            &[
                Engine::Cuda,
                Engine::Turbo,
                Engine::Draft,
                Engine::TurboDraft,
                Engine::Cpu,
            ]
        }
    } else {
        &[Engine::Cpu]
    };
    let mut best: Option<(Duration, Engine)> = None;
    for &engine in options {
        report(format!("Testing {}…", engine.label()));
        let start = Instant::now();
        let reply = crate::local_ai::run_variant(
            &assets,
            tier,
            engine,
            "What is the capital of France? Give its name and one well-known landmark in that city.",
            &[],
            &AtomicU64::new(0),
            0,
        );
        let duration = start.elapsed();
        if reply.is_some_and(|s| s.to_lowercase().contains("paris"))
            && best.is_none_or(|(elapsed, _)| duration < elapsed)
        {
            best = Some((duration, engine));
        }
    }
    let (elapsed, engine) =
        best.ok_or("This model did not pass the local test. Your current model is still active.")?;
    let key = match engine {
        Engine::Cpu => "cpu",
        Engine::Cuda => "cuda",
        Engine::Turbo => "turbo",
        Engine::Draft => "draft",
        Engine::TurboDraft => "turbo-draft",
    };
    let temporary = root.join("selected.tmp");
    fs::write(&temporary, format!("{}\n{key}\n", tier.key()))?;
    fs::rename(temporary, selection())?;
    Ok(format!(
        "{} using {} · {:.1}s test",
        tier.label(),
        engine.label(),
        elapsed.as_secs_f32()
    ))
}
