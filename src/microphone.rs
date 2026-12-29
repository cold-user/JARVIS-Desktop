//! Fixed WinMM buffers owned until waveInReset returns them to this thread.
use windows::{Win32::Media::Audio::*, core::PSTR};
const N: usize = 24;
pub type Block = [i16; 640];
const HDR: u32 = std::mem::size_of::<WAVEHDR>() as u32;
#[derive(Clone, Debug)]
pub struct Input {
    pub id: u32,
    pub name: String,
}
pub fn inputs() -> Vec<Input> {
    let count = unsafe { waveInGetNumDevs() };
    (0..count)
        .filter_map(|id| {
            let mut caps = WAVEINCAPSW::default();
            let size = std::mem::size_of::<WAVEINCAPSW>() as u32;
            if unsafe { waveInGetDevCapsW(id as usize, &mut caps, size) } != 0 {
                return None;
            }
            let product = caps.szPname;
            let end = product
                .iter()
                .position(|&c| c == 0)
                .unwrap_or(product.len());
            let name = String::from_utf16_lossy(&product[..end]);
            Some(Input { id, name })
        })
        .collect()
}
fn preference() -> std::path::PathBuf {
    crate::desktop::view_request_path().with_file_name("microphone.txt")
}
pub fn selection() -> u32 {
    let Ok(value) = std::fs::read_to_string(preference()) else {
        return WAVE_MAPPER;
    };
    let Some((id, name)) = value.trim().split_once('\t') else {
        return WAVE_MAPPER;
    };
    let choices = inputs();
    if let Some(device) = choices
        .iter()
        .find(|d| d.name == name && id.parse::<u32>().ok() == Some(d.id))
    {
        return device.id;
    }
    let mut matching = choices.iter().filter(|d| d.name == name);
    match (matching.next(), matching.next()) {
        (Some(device), None) => device.id,
        _ => WAVE_MAPPER,
    }
}
pub fn save_selection(id: u32) -> std::io::Result<()> {
    let value = if id == WAVE_MAPPER {
        String::new()
    } else {
        let device = inputs()
            .into_iter()
            .find(|device| device.id == id)
            .ok_or_else(|| std::io::Error::other("That microphone is no longer connected"))?;
        format!("{}\t{}", device.id, device.name)
    };
    std::fs::create_dir_all(preference().parent().unwrap())?;
    std::fs::write(preference(), value)
}
pub struct Mic {
    handle: HWAVEIN,
    headers: Box<[WAVEHDR; N]>,
    samples: Box<[Block; N]>,
    index: usize,
    prepared: usize,
}
impl Mic {
    pub fn open() -> Result<Self, u32> {
        Self::open_device(selection())
    }
    pub fn open_device(device: u32) -> Result<Self, u32> {
        let mut h = HWAVEIN::default();
        unsafe {
            let rc = waveInOpen(
                Some(&mut h),
                device,
                &crate::speech::format(),
                None,
                None,
                CALLBACK_NULL,
            );
            if rc != 0 {
                return Err(rc);
            }
            let mut mic = Self {
                handle: h,
                headers: Box::new([WAVEHDR::default(); N]),
                samples: Box::new([[0; 640]; N]),
                index: 0,
                prepared: 0,
            };
            for i in 0..N {
                let hdr = &mut mic.headers[i];
                hdr.lpData = PSTR(mic.samples[i].as_mut_ptr().cast());
                hdr.dwBufferLength = 1280;
                let rc = waveInPrepareHeader(h, hdr, HDR);
                if rc != 0 {
                    return Err(rc);
                }
                mic.prepared += 1;
                let rc = waveInAddBuffer(h, hdr, HDR);
                if rc != 0 {
                    return Err(rc);
                }
            }
            let rc = waveInStart(h);
            if rc != 0 {
                return Err(rc);
            }
            Ok(mic)
        }
    }
    pub fn read(&mut self) -> Option<Block> {
        unsafe {
            let hdr = &raw mut self.headers[self.index];
            let flags = (&raw const (*hdr).dwFlags).read_unaligned();
            if flags & WHDR_DONE == 0 {
                return None;
            }
            let mut block = self.samples[self.index];
            let valid = ((*hdr).dwBytesRecorded as usize / 2).min(block.len());
            block[valid..].fill(0);
            (*hdr).dwBytesRecorded = 0;
            if waveInAddBuffer(self.handle, hdr, HDR) != 0 {
                return None;
            }
            self.index = (self.index + 1) % N;
            Some(block)
        }
    }
}
impl Drop for Mic {
    fn drop(&mut self) {
        unsafe {
            waveInReset(self.handle);
            for hdr in &mut self.headers[..self.prepared] {
                waveInUnprepareHeader(self.handle, hdr, HDR);
            }
            waveInClose(self.handle);
        }
    }
}
pub fn rms(pcm: &[i16]) -> f32 {
    (pcm.iter()
        .map(|&x| (x as f32 / 32768.).powi(2))
        .sum::<f32>()
        / pcm.len() as f32)
        .sqrt()
}
#[derive(Default)]
pub struct Detector {
    floor: f32,
    burst: Option<(u64, f32, f32, f32, u8)>,
    first: Option<(u64, f32, f32, u64)>,
    cool: u64,
    clock: u64,
}
impl Detector {
    pub fn clear_pair(&mut self) {
        self.first = None;
    }
    pub fn bin(&mut self, pcm: &[i16]) -> (bool, Option<u64>) {
        self.clock += 5;
        let t = self.clock;
        let level = rms(pcm);
        let mut silent = (false, None);
        if self.burst.is_none() {
            if level < (self.floor * 4.2).max(0.0038) {
                self.floor = 0.96 * self.floor + 0.04 * level;
                return silent;
            }
            self.burst = Some((t, self.floor, 0., 0., 0));
        }
        let (start, floor, mut peak, mut bright, mut quiet) = self.burst.take().unwrap();
        let age = t - start;
        if level > peak * 0.65 && age < 50 {
            let high = pcm
                .windows(2)
                .map(|p| ((p[1] as f32 - p[0] as f32) / 32768.).powi(2))
                .sum::<f32>();
            bright = bright.max((high / (pcm.len() - 1) as f32).sqrt() / level.max(0.001));
        }
        peak = level.max(peak);
        quiet = if level < (floor * 2.).max(peak * 0.23).max(0.0012) {
            quiet + 1
        } else {
            0
        };
        if age > 150 {
            self.floor = self.floor.max(level);
            self.first = None;
            return silent;
        }
        if quiet < 3 {
            self.burst = Some((start, floor, peak, bright, quiet));
            return silent;
        }
        if age <= 65 && bright >= 0.72 && peak >= (floor * 5.).max(0.0038) {
            silent.1 = Some(age)
        }
        let threshold = if bright >= 0.9 && peak >= floor * 9. {
            0.026
        } else {
            0.035
        };
        if t < self.cool || age > 105 || peak < (floor * 5.).max(threshold) || bright < 0.62 {
            return silent;
        }
        if let Some((last, old, b, d)) = self.first {
            let gap = start - last;
            if gap < 200 {
                return silent;
            }
            if gap <= 740
                && (0.37..=2.7).contains(&(peak / old))
                && (bright - b).abs() < 0.44
                && age.abs_diff(d) < 41
            {
                self.first = None;
                self.cool = t + 900;
                return (true, None);
            }
        }
        self.first = Some((start, peak, bright, age));
        silent
    }
}
#[test]
fn clap_pair_and_snap() {
    for (spacing, expected) in [(15, 0), (80, 1), (190, 0)] {
        let mut d = Detector::default();
        let mut claps = 0;
        let mut snaps = 0;
        for i in 0..240 {
            let bin: [i16; 80] = std::array::from_fn(|j| {
                if i == 5 || i == 5 + spacing {
                    if j % 2 == 0 { 9000 } else { -9000 }
                } else {
                    0
                }
            });
            let (c, s) = d.bin(&bin);
            claps += c as u32;
            snaps += s.is_some() as u32;
        }
        assert_eq!(claps, expected);
        assert!(snaps > 0);
    }
}
#[test]
#[ignore]
fn live_microphone() {
    let mut m = Mic::open().unwrap();
    let t = std::time::Instant::now();
    let mut count = 0;
    while t.elapsed().as_millis() < 650 {
        if m.read().is_some() {
            count += 1
        };
        std::thread::sleep(std::time::Duration::from_millis(5))
    }
    println!("{count} microphone blocks received and discarded");
    assert!(count > 3)
}

#[test]
#[ignore = "opens microphone inputs briefly and reports levels and wake matches"]
fn guided_microphone_check() {
    use std::{
        path::PathBuf,
        thread,
        time::{Duration, Instant},
    };
    let dir = PathBuf::from(std::env::var_os("TEST_VOICE").unwrap());
    let _apartment = crate::speech::Apartment::init().unwrap();
    let mut devices = inputs();
    devices.insert(
        0,
        Input {
            id: WAVE_MAPPER,
            name: "Windows default".into(),
        },
    );
    println!("Remembered input ID: {}", selection());
    let mut open = Vec::new();
    for device in devices {
        match (Mic::open_device(device.id), crate::wake::Spotter::new(&dir)) {
            (Ok(mic), Ok(wake)) => open.push((device, mic, wake, 0_f32, 0_u32, 0_u32)),
            (Err(error), _) => println!(
                "Input {} {} failed to open: {error}",
                device.id, device.name
            ),
            (_, Err(error)) => panic!("Wake detector failed: {error}"),
        }
    }
    let started = Instant::now();
    let length = std::env::var("JARVIS_TEST_SECONDS")
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(18_u64)
        .clamp(3, 30);
    assert!(!open.is_empty(), "No Windows input could be opened");
    println!("Listening for {length} seconds. No microphone audio is saved.");
    while started.elapsed() < Duration::from_secs(length) {
        for (_, mic, wake, peak, matches, blocks) in &mut open {
            for _ in 0..10 {
                let Some(samples) = mic.read() else { break };
                let level = rms(&samples);
                *peak = peak.max(level);
                *blocks += 1;
                if wake.receive(&crate::wake::normalized_block(&samples, level)) {
                    *matches += 1;
                }
            }
        }
        thread::sleep(Duration::from_millis(6));
    }
    for (device, _, _, peak, matches, blocks) in &open {
        println!(
            "Input {} | {} | peak {:.4} | {} blocks | {} wake matches",
            device.id, device.name, peak, blocks, matches
        );
    }
}

#[test]
#[ignore = "live headset test; keeps audio and transcripts in memory"]
fn guided_wake_pipeline() {
    let _com = crate::speech::Apartment::init().unwrap();
    let mut mic = Mic::open().unwrap();
    let decoder = crate::speech::Decoder::new().unwrap();
    let voice = std::env::var_os("TEST_VOICE").unwrap();
    let mut wake = crate::wake::Spotter::new(std::path::Path::new(&voice)).unwrap();
    let until = std::time::Instant::now() + std::time::Duration::from_secs(22);
    let mut samples = Vec::new();
    let mut hits = 0;
    let mut peak = 0_f32;
    while std::time::Instant::now() < until {
        if let Some(block) = mic.read() {
            let level = rms(&block);
            peak = peak.max(level);
            hits += u32::from(wake.receive(&crate::wake::normalized_block(&block, level)));
            samples.extend(block);
        } else {
            std::thread::sleep(std::time::Duration::from_millis(6));
        }
    }
    let peak_sample = samples
        .iter()
        .map(|x| x.unsigned_abs())
        .max()
        .unwrap_or(1)
        .max(1);
    let gain = (22500. / f32::from(peak_sample)).clamp(1., 16.);
    for s in &mut samples {
        *s = (f32::from(*s) * gain) as i16;
    }
    println!(
        "Input {} RMS peak {peak:.4}, {hits} neural wake matches",
        selection()
    );
    for (index, clip) in samples.chunks(4 * 16000).enumerate() {
        if rms(clip) < 0.002 {
            continue;
        }
        for grammar in [true, false] {
            let words = decoder.decode(clip, grammar);
            let summary = match words {
                Ok(words) => {
                    let words = words.to_lowercase();
                    format!(
                        "wake={}, time={}, words={}",
                        words.contains("jarvis"),
                        words.contains("time"),
                        words.split_whitespace().count()
                    )
                }
                Err(error) => format!("error {error}"),
            };
            println!("Clip {} grammar={grammar} {summary}", index + 1);
        }
    }
}
