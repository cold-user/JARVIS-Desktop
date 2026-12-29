use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    io::Read,
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    process::Command,
};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

fn version(tag: &str) -> Option<(u32, u32, u32, u32)> {
    let (release, beta) = tag.strip_prefix('v')?.split_once("-beta.")?;
    let mut parts = release.split('.');
    let result = (
        parts.next()?.parse().ok()?,
        parts.next()?.parse().ok()?,
        parts.next()?.parse().ok()?,
        beta.parse().ok()?,
    );
    (parts.next().is_none()).then_some(result)
}

pub(crate) fn curl(
    url: &str,
    seconds: &str,
    max_bytes: &str,
    file: Option<&Path>,
) -> Result<Vec<u8>> {
    let program = PathBuf::from(std::env::var_os("SystemRoot").ok_or("Missing SystemRoot")?)
        .join("System32/curl.exe");
    let mut command = Command::new(program);
    command.creation_flags(0x08000000).args([
        "--disable",
        "--fail",
        "--silent",
        "--show-error",
        "--location",
        "--proto",
        "=https",
        "--proto-redir",
        "=https",
        "--max-redirs",
        "4",
        "--connect-timeout",
        "6",
        "--max-time",
        seconds,
        "--max-filesize",
        max_bytes,
        "--user-agent",
        "JARVIS-Desktop-Updater",
    ]);
    if let Some(path) = file {
        command.arg("--output").arg(path);
    }
    let output = command.arg(url).output()?;
    if !output.status.success() {
        return Err("GitHub update download failed".into());
    }
    Ok(output.stdout)
}

fn valid_repo(repo: &str) -> bool {
    let Some((owner, name)) = repo.split_once('/') else {
        return false;
    };
    [owner, name].iter().all(|part| {
        !part.is_empty()
            && *part != "."
            && *part != ".."
            && part
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'-' | b'_'))
    })
}

pub(crate) fn digest(path: &Path) -> Result<String> {
    let mut hasher = Sha256::new();
    let mut file = File::open(path)?;
    let mut buffer = [0; 65536];
    loop {
        let count = file.read(&mut buffer)?;
        if count == 0 {
            break;
        }
        hasher.update(&buffer[..count]);
    }
    Ok(hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect())
}

fn check(repo: &str, cache: &Path, installed_tag: &str) -> Result<Option<PathBuf>> {
    if !valid_repo(repo) {
        return Err("Invalid update channel".into());
    }
    let releases = curl(
        &format!("https://api.github.com/repos/{repo}/releases?per_page=30"),
        "20",
        "2097152",
        None,
    )?;
    let releases: Vec<serde_json::Value> = serde_json::from_slice(&releases)?;
    let current = version(installed_tag).ok_or("Invalid build version")?;
    let Some((_, tag, name)) = releases
        .iter()
        .filter_map(|release| {
            if release["draft"].as_bool()? {
                return None;
            }
            let tag = release["tag_name"].as_str()?;
            let number = version(tag)?;
            let name = "Setup.msi";
            let assets = release["assets"].as_array()?;
            let has = |name| {
                assets
                    .iter()
                    .any(|asset| asset["name"].as_str() == Some(name))
            };
            (number > current && has(name) && has("SHA256SUMS.txt")).then_some((number, tag, name))
        })
        .max_by_key(|(number, _, _)| *number)
    else {
        return Ok(None);
    };
    let release_url = format!("https://github.com/{repo}/releases/download/{tag}");
    let checksums = String::from_utf8(curl(
        &format!("{release_url}/SHA256SUMS.txt"),
        "20",
        "65536",
        None,
    )?)?;
    let expected = checksums
        .lines()
        .find_map(|line| {
            let (hash, file) = line.split_once("  ")?;
            (file.trim() == name && hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit()))
                .then_some(hash)
        })
        .ok_or("Missing installer checksum")?;
    fs::create_dir_all(cache)?;
    let destination = cache.join(format!("JARVIS-{tag}-Setup.msi"));
    if digest(&destination).is_ok_and(|hash| hash.eq_ignore_ascii_case(expected)) {
        return Ok(Some(destination));
    }
    let part = destination.with_extension("download");
    let download = (|| -> Result<()> {
        curl(
            &format!("{release_url}/{name}"),
            "1800",
            "2000000000",
            Some(&part),
        )?;
        if !digest(&part)?.eq_ignore_ascii_case(expected) {
            return Err("Downloaded installer failed checksum verification".into());
        }
        fs::rename(&part, &destination)?;
        Ok(())
    })();
    if download.is_err() {
        let _ = fs::remove_file(&part);
    }
    download?;
    Ok(Some(destination))
}

pub fn start(ctx: eframe::egui::Context) -> Option<std::sync::mpsc::Receiver<Option<PathBuf>>> {
    let repo = fs::read_to_string(crate::folder().join("update-repo.txt")).ok()?;
    let repo = repo.trim().to_owned();
    if !valid_repo(&repo) {
        return None;
    }
    let profile = crate::desktop::view_request_path().with_file_name("online-updates.txt");
    if !fs::read_to_string(&profile).is_ok_and(|s| s.trim() == "on") {
        return None;
    }
    let (sender, receiver) = std::sync::mpsc::channel();
    std::thread::Builder::new()
        .name("JARVIS update".into())
        .spawn(move || {
            let result = check(
                &repo,
                &profile.with_file_name("Updates"),
                concat!("v", env!("CARGO_PKG_VERSION")),
            );
            let _ = sender.send(result.ok().flatten());
            ctx.request_repaint();
        })
        .ok()?;
    Some(receiver)
}

#[test]
fn versions_and_update_paths() {
    assert!(version("v0.1.0-beta.11") > version("v0.1.0-beta.3"));
    assert!(version("v0.1.0-beta.3/../test").is_none());
    assert!(valid_repo("owner/JARVIS-Desktop"));
    assert!(!valid_repo("owner/.."));
    assert!(!valid_repo("owner/repo?x"));
}

#[test]
#[ignore = "downloads the full MSI from GitHub"]
fn published_release_update() {
    let repo = std::env::var("JARVIS_TEST_REPO").unwrap();
    let cache = std::env::temp_dir().join(format!("Jarvis-update-test-{}", std::process::id()));
    let path = check(&repo, &cache, "v0.1.0-beta.3").unwrap().unwrap();
    assert_eq!(
        path.file_name().unwrap(),
        concat!("JARVIS-v", env!("CARGO_PKG_VERSION"), "-Setup.msi")
    );
    assert!(
        check(&repo, &cache, concat!("v", env!("CARGO_PKG_VERSION")))
            .unwrap()
            .is_none()
    );
    fs::remove_file(path).unwrap();
    fs::remove_dir(cache).unwrap();
}

pub fn launch(path: &Path) -> std::io::Result<std::process::Child> {
    let windows = std::env::var_os("SystemRoot")
        .ok_or_else(|| std::io::Error::other("Missing Windows folder"))?;
    Command::new(PathBuf::from(windows).join("System32/msiexec.exe"))
        .arg("/i")
        .arg(path)
        .spawn()
}
