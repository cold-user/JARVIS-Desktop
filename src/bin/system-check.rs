use sha2::{Digest, Sha256};
use std::{
    io::{Read, Write},
    process::Command,
};
fn check() -> Result<(), Box<dyn std::error::Error>> {
    let exe = std::env::current_exe()?;
    let root = exe.parent().unwrap();
    let mut list = std::fs::read_to_string(root.join("Data/checksums.txt"))?;
    if !root.join("Data/chat.txt").is_file() {
        list.push_str(&std::fs::read_to_string(root.join("Data/AI/files.txt"))?);
    }
    for line in list.lines() {
        let (hash, path) = line.split_once("  ").ok_or("Malformed checksum")?;
        let mut file = std::fs::File::open(root.join(path))?;
        let mut digest = Sha256::new();
        let mut buf = [0; 65536];
        loop {
            let n = file.read(&mut buf)?;
            if n == 0 {
                break;
            }
            digest.update(&buf[..n]);
        }
        let actual = digest
            .finalize()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>();
        if !hash.eq_ignore_ascii_case(&actual) {
            return Err(format!("Damaged file: {path}").into());
        }
    }
    println!("Program and model checksums OK");
    let out = Command::new(root.join("JARVIS Beta.exe"))
        .arg("--check")
        .output()?;
    print!("{}", String::from_utf8_lossy(&out.stdout));
    if !out.status.success() {
        eprintln!("{}", String::from_utf8_lossy(&out.stderr));
        return Err(format!("Diagnostic failed ({})", out.status).into());
    }
    Ok(())
}
fn main() {
    let result = check();
    match &result {
        Ok(()) => println!("Passed. For a live test start JARVIS Beta.exe."),
        Err(e) => println!(
            "Check failed. {e}. Check your Windows English speech pack or repair JARVIS from Installed apps."
        ),
    }
    if !std::env::args_os().any(|a| a == "--batch") {
        print!("Press Enter to close.");
        let _ = std::io::stdout().flush();
        let _ = std::io::stdin().read_line(&mut String::new());
    }
    if result.is_err() {
        std::process::exit(1);
    }
}
