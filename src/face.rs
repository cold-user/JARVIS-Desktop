use crate::landmarks::Tracker;
use std::{
    io::Write,
    path::{Path, PathBuf},
    time::Instant,
};
use windows::{
    Win32::{
        Foundation::{HLOCAL, LocalFree},
        Security::Cryptography::*,
    },
    core::PCWSTR,
};
type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
use std::{
    cell::RefCell,
    io::Read,
    os::windows::process::CommandExt,
    process::{Child, Command, Stdio},
};
// A fresh WinML host per verification keeps COM state and model lifetimes isolated.
struct Encoder(RefCell<Child>);
impl Encoder {
    fn new(folder: &Path) -> Result<Self> {
        let child = Command::new(folder.join("face-encoder.exe"))
            .creation_flags(0x08000000)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        Ok(Self(RefCell::new(child)))
    }
    fn encode(&self, rgb: &[u8]) -> Result<Vec<f32>> {
        if rgb.len() != 112 * 112 * 3 {
            return Err("Invalid face dimensions".into());
        }
        let mut child = self.0.borrow_mut();
        child.stdin.as_mut().unwrap().write_all(rgb)?;
        let mut buf = [0; 512];
        child.stdout.as_mut().unwrap().read_exact(&mut buf)?;
        Ok(buf
            .chunks_exact(4)
            .map(|p| f32::from_le_bytes(p.try_into().unwrap()))
            .collect())
    }
}
impl Drop for Encoder {
    fn drop(&mut self) {
        let child = self.0.get_mut();
        drop(child.stdin.take());
        let _ = child.wait();
    }
}
fn protect(input: &[u8], decrypt: bool) -> Result<Vec<u8>> {
    if input.len() > 1_000_000 {
        return Err("Invalid reference size".into());
    }
    let blob = CRYPT_INTEGER_BLOB {
        cbData: input.len() as u32,
        pbData: input.as_ptr().cast_mut(),
    };
    let mut out = CRYPT_INTEGER_BLOB::default();
    unsafe {
        if decrypt {
            CryptUnprotectData(&blob, None, None, None, None, 1, &mut out)?;
        } else {
            CryptProtectData(&blob, PCWSTR::null(), None, None, None, 1, &mut out)?;
        }
        let result = std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec();
        let _ = LocalFree(Some(HLOCAL(out.pbData.cast())));
        Ok(result)
    }
}
fn similarity(a: &[f32], b: &[f32]) -> f32 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}
// Inverse least-squares similarity transform into SFace's canonical 112px crop.
fn align(frame: &[u8], mesh: &[[f32; 3]], enroll: bool) -> Option<Vec<u8>> {
    if mesh.len() != 478 || frame.len() != 960 * 540 * 3 {
        return None;
    }
    let source = [468, 473, 1, 61, 291].map(|i| [mesh[i][0] * 960., mesh[i][1] * 540.]);
    let target = [
        [38.2946, 51.6963],
        [73.5318, 51.5014],
        [56.0252, 71.7366],
        [41.5493, 92.3655],
        [70.7299, 92.2041],
    ];
    let span = source[1][0] - source[0][0];
    if span < if enroll { 44. } else { 27. } {
        return None;
    }
    let mean = |p: [[f32; 2]; 5]| [0, 1].map(|i| p.iter().map(|x| x[i]).sum::<f32>() / 5.);
    let [x, y] = mean(source);
    let [u, v] = mean(target);
    let (mut a, mut b, mut d) = (0., 0., 0.);
    for i in 0..5 {
        let (sx, sy) = (source[i][0] - x, source[i][1] - y);
        let (dx, dy) = (target[i][0] - u, target[i][1] - v);
        a += sx * dx + sy * dy;
        b += sy * dx - sx * dy;
        d += dx * dx + dy * dy;
    }
    a /= d;
    b /= d;
    let mut out = vec![0; 112 * 112 * 3];
    for j in 0..112 {
        for i in 0..112 {
            let (dx, dy) = (i as f32 - u, j as f32 - v);
            let px = (x + a * dx - b * dy).round() as i32;
            let py = (y + b * dx + a * dy).round() as i32;
            if !(0..960).contains(&px) || !(0..540).contains(&py) {
                return None;
            }
            let at = (py * 960 + px) as usize * 3;
            let dst = (j * 112 + i) * 3;
            out[dst..dst + 3].copy_from_slice(&frame[at..at + 3]);
        }
    }
    let mut contrast = 0.;
    for i in 112..112 * 111 {
        let lum = |k: usize| out[k * 3 + 1] as f32;
        let lap = 4. * lum(i) - lum(i - 1) - lum(i + 1) - lum(i - 112) - lum(i + 112);
        contrast += lap * lap;
    }
    (contrast > 22. * 112. * 110.).then_some(out)
}
pub struct Gate {
    tracker: Tracker,
    encoder: Encoder,
    reference: PathBuf,
    owner: Option<Vec<f32>>,
    candidate: Option<Vec<f32>>,
    start: Instant,
    since: Instant,
    count: u32,
    shown: bool,
}
impl Gate {
    pub fn new(folder: &Path, reference: PathBuf, enroll: bool) -> Result<Self> {
        let encoder = Encoder::new(folder)?;
        let owner = if enroll {
            if reference.exists() {
                return Err("Existing reference".into());
            }
            None
        } else {
            let png = protect(&std::fs::read(&reference)?, true)?;
            let image =
                image::load_from_memory_with_format(&png, image::ImageFormat::Png)?.into_rgb8();
            if image.dimensions() != (112, 112) {
                return Err("Bad reference".into());
            }
            Some(encoder.encode(&image)?)
        };
        Ok(Self {
            tracker: Tracker::new(folder, true)?,
            encoder,
            reference,
            owner,
            candidate: None,
            start: Instant::now(),
            since: Instant::now(),
            count: 0,
            shown: false,
        })
    }
    pub fn check(&mut self, frame: &[u8], time: i64) -> Result<(u8, Option<Vec<[f32; 3]>>)> {
        if self.start.elapsed().as_secs() >= 14 {
            return Ok((5, None));
        }
        let mut faces = self.tracker.run(frame, 960, 540, time)?;
        if faces.len() > 1 {
            return Ok((3, None));
        }
        let enroll = self.owner.is_none();
        let Some(crop) = faces.first().and_then(|f| align(frame, f, enroll)) else {
            self.count = 0;
            self.candidate = None;
            return Ok((0, None));
        };
        let vector = self.encoder.encode(&crop)?;
        if self
            .owner
            .as_ref()
            .is_some_and(|o| similarity(o, &vector) < 0.46)
        {
            self.count = 0;
            self.candidate = None;
            return Ok((
                if self.start.elapsed().as_secs() > 6 {
                    4
                } else {
                    0
                },
                None,
            ));
        }
        if self
            .candidate
            .as_ref()
            .is_none_or(|v| similarity(v, &vector) < if enroll { 0.55 } else { 0.48 })
        {
            self.since = Instant::now();
            self.count = 0;
            self.candidate = Some(vector);
        }
        self.count += 1;
        if !self.shown && !enroll {
            self.shown = true;
            return Ok((9, faces.pop()));
        }
        if self.count < if enroll { 6 } else { 3 }
            || self.since.elapsed().as_millis() < if enroll { 1200 } else { 320 }
        {
            return Ok((0, None));
        }
        if enroll {
            let mut buf = std::io::Cursor::new(Vec::new());
            image::RgbImage::from_raw(112, 112, crop)
                .unwrap()
                .write_to(&mut buf, image::ImageFormat::Png)?;
            let bytes = protect(buf.get_ref(), false)?;
            let tmp = self
                .reference
                .with_extension(format!("tmp-{}", std::process::id()));
            let mut file = std::fs::File::create_new(&tmp)?;
            file.write_all(&bytes)?;
            file.sync_all()?;
            drop(file);
            std::fs::hard_link(&tmp, &self.reference)?;
            std::fs::remove_file(tmp)?;
            Ok((2, None))
        } else {
            Ok((1, None))
        }
    }
}
pub fn probe(folder: &Path) -> Result<()> {
    let encoder = Encoder::new(folder)?;
    let v = encoder.encode(&vec![128; 112 * 112 * 3])?;
    if similarity(&v, &v) < 0.99 {
        return Err("Encoder test failed".into());
    }
    if protect(&protect(b"temporary self-test", false)?, true)? != b"temporary self-test" {
        return Err("DPAPI unavailable".into());
    }
    Ok(())
}
#[test]
#[ignore]
fn face_model() {
    unsafe {
        windows::Win32::System::WinRT::RoInitialize(
            windows::Win32::System::WinRT::RO_INIT_MULTITHREADED,
        )
        .unwrap();
    }
    probe(&PathBuf::from(std::env::var_os("NATIVE_DATA").unwrap())).unwrap()
}

#[test]
#[ignore]
fn reference_roundtrip() {
    unsafe {
        windows::Win32::System::WinRT::RoInitialize(
            windows::Win32::System::WinRT::RO_INIT_MULTITHREADED,
        )
        .unwrap();
    }
    let folder = PathBuf::from(std::env::var_os("NATIVE_DATA").unwrap());
    let path = std::env::temp_dir().join(format!("Jarvis-test-{}.dpapi", std::process::id()));
    assert!(!path.exists());
    let face = image::open(std::env::var_os("TEST_FACE").unwrap())
        .unwrap()
        .resize_exact(355, 420, image::imageops::FilterType::Triangle)
        .into_rgb8();
    let mut scene = image::RgbImage::new(960, 540);
    let mut gate = Gate::new(&folder, path.clone(), true).unwrap();
    assert_eq!(gate.check(&scene, 1).unwrap().0, 0);
    image::imageops::replace(&mut scene, &face, 40, 60);
    image::imageops::replace(&mut scene, &face, 530, 60);
    assert_eq!(gate.check(&scene, 50).unwrap().0, 3);
    assert!(!path.exists());
    let mut scene = image::RgbImage::new(960, 540);
    image::imageops::replace(&mut scene, &face, 280, 60);
    let mut gate = Gate::new(&folder, path.clone(), true).unwrap();
    for i in 1..=5 {
        assert_eq!(gate.check(&scene, i * 80).unwrap().0, 0);
    }
    gate.since -= std::time::Duration::from_secs(2);
    assert_eq!(gate.check(&scene, 600).unwrap().0, 2);
    assert!(Gate::new(&folder, path.clone(), true).is_err());
    let mut gate = Gate::new(&folder, path.clone(), false).unwrap();
    std::fs::remove_file(path).unwrap();
    assert_eq!(gate.check(&scene, 1).unwrap().0, 9);
    assert_eq!(gate.check(&scene, 100).unwrap().0, 0);
    gate.since -= std::time::Duration::from_secs(1);
    assert_eq!(gate.check(&scene, 510).unwrap().0, 1);
}
