//! Fixed WinMM buffers owned until waveInReset returns them to this thread.
use windows::{Win32::Media::Audio::*, core::PSTR};
const N: usize = 24;
pub type Block = [i16; 640];
const HDR: u32 = std::mem::size_of::<WAVEHDR>() as u32;
pub struct Mic {
    handle: HWAVEIN,
    headers: Box<[WAVEHDR; N]>,
    samples: Box<[Block; N]>,
    index: usize,
    prepared: usize,
}
impl Mic {
    pub fn open() -> Result<Self, u32> {
        let mut h = HWAVEIN::default();
        unsafe {
            let rc = waveInOpen(
                Some(&mut h),
                WAVE_MAPPER,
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
            let block = self.samples[self.index];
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
