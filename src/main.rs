#![windows_subsystem = "windows"]

mod assistant;
mod camera;
mod desktop;
mod hands;
mod hologram;
mod pointer;
mod reactor;
mod service;

use std::io;

use eframe::egui;
use windows_sys::Win32::{
    Foundation::{CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HANDLE},
    System::Threading::CreateMutexW,
};

struct Instance(HANDLE);

impl Instance {
    fn acquire(preview: bool) -> io::Result<Option<Self>> {
        let name = if preview {
            "Local\\SnowfallStudios.JARVIS.BetaPreview\0"
        } else {
            "Local\\SnowfallStudios.JARVIS.PublicBeta\0"
        };
        let name: Vec<_> = name.encode_utf16().collect();
        let handle = unsafe { CreateMutexW(std::ptr::null(), 0, name.as_ptr()) };
        if handle.is_null() {
            return Err(io::Error::last_os_error());
        }
        let instance = Self(handle);
        Ok((unsafe { GetLastError() } != ERROR_ALREADY_EXISTS).then_some(instance))
    }
}

impl Drop for Instance {
    fn drop(&mut self) {
        unsafe { CloseHandle(self.0) };
    }
}

fn folder() -> std::path::PathBuf {
    std::env::current_exe()
        .unwrap()
        .parent()
        .unwrap()
        .join("Data")
}
fn edition() -> &'static str {
    static EDITION: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    EDITION
        .get_or_init(|| std::fs::read_to_string(folder().join("edition.txt")).unwrap_or_default())
        .trim()
}
fn main() -> Result<(), Box<dyn std::error::Error>> {
    if std::env::args_os().nth(1).is_some_and(|s| s == "--check") {
        if !matches!(edition(), "Lite" | "Standard" | "Pro") {
            return Err("Unknown edition".into());
        }
        println!("JARVIS {} {}", edition(), env!("CARGO_PKG_VERSION"));
        let words = speech::probe()?;
        println!("Offline speech: {words}");
        if !words.to_lowercase().contains("track my hand")
            || !words.to_lowercase().contains("what time is it")
        {
            return Err("Check Windows English voice and recognizer".into());
        }
        for face in [false, true] {
            let mut tracker = landmarks::Tracker::new(&folder(), face)?;
            if !tracker
                .run(&vec![0; 960 * 540 * 3], 960, 540, 1)?
                .is_empty()
            {
                return Err("Unexpected landmarks".into());
            }
        }
        face::probe(&folder())?;
        println!("Hand and face inference, encrypted storage OK");
        return Ok(());
    }
    let arguments = desktop::Arguments::parse()?;
    std::fs::create_dir_all(desktop::view_request_path().with_file_name("Hands"))?;
    let Some(_instance) = Instance::acquire(arguments.offline)? else {
        if !arguments.offline {
            std::fs::write(desktop::view_request_path(), "camera")?;
        }
        return Ok(());
    };
    if !arguments.offline {
        let _ = std::fs::remove_file(desktop::view_request_path());
    }
    let options = eframe::NativeOptions {
        depth_buffer: 24,
        multisampling: match edition() {
            "Lite" => 0,
            "Pro" => 4,
            _ => 2,
        },
        viewport: egui::ViewportBuilder::default()
            .with_title(format!("JARVIS Desktop · {} Beta", edition()))
            .with_fullscreen(true)
            .with_position([0., 0.])
            .with_transparent(true)
            .with_decorations(false),
        ..Default::default()
    };
    eframe::run_native(
        "JARVIS",
        options,
        Box::new(move |cc| Ok(Box::new(desktop::Desktop::new(cc, arguments)))),
    )?;
    Ok(())
}
mod capture;
mod face;
mod landmarks;
mod microphone;
mod speech;
mod update;
