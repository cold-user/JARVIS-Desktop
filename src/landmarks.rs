//! Windows x64 MediaPipe Tasks C ABI, pinned to the included native library.
use libloading::Library;
use std::{
    ffi::{CStr, c_void},
    path::Path,
    ptr::null_mut,
};
type Ptr = *mut c_void;
#[repr(C)]
struct Base {
    buffer: *const u8,
    len: u32,
    path: Ptr,
    fd: i32,
    delegate: i32,
    host: i32,
    system: i32,
    metadata: [Ptr; 5],
    threads: i32,
    xnn: u8,
    gpu: [Ptr; 3],
    backend: i32,
    runtime: [Ptr; 3],
}
#[repr(C)]
struct Options {
    base: Base,
    mode: i32,
    count: i32,
    detect: f32,
    presence: f32,
    track: f32,
    blend: u8,
    matrix: u8,
    callback: Ptr,
    user: Ptr,
}
#[repr(C)]
struct Point {
    x: f32,
    y: f32,
    z: f32,
    has_visibility: u8,
    visibility: f32,
    has_presence: u8,
    presence: f32,
    name: Ptr,
}
#[repr(C)]
struct List<T> {
    ptr: *const T,
    n: u32,
}
#[repr(C)]
struct Results([List<List<Point>>; 3]);
type Create = unsafe extern "C" fn(*const Options, *mut Ptr, *mut Ptr) -> i32;
type Image = unsafe extern "C" fn(i32, i32, i32, *const u8, i32, *mut Ptr, *mut Ptr) -> i32;
type Detect = unsafe extern "C" fn(Ptr, Ptr, Ptr, i64, *mut Results, *mut Ptr) -> i32;
type Free = unsafe extern "C" fn(Ptr);
type End = unsafe extern "C" fn(Ptr, *mut Ptr) -> i32;

pub struct Tracker {
    handle: Ptr,
    face: bool,
    image: Image,
    detect: Detect,
    free_image: Free,
    free_result: Free,
    free_error: Free,
    end: End,
    _weights: Vec<u8>,
    _library: Library,
}
fn error(ptr: Ptr, free: Free) -> String {
    if ptr.is_null() {
        return "Native model operation failed".into();
    }
    unsafe {
        let msg = CStr::from_ptr(ptr.cast()).to_string_lossy().into_owned();
        free(ptr);
        msg
    }
}
impl Tracker {
    pub fn new(folder: &Path, face: bool) -> Result<Self, String> {
        let kind = if face { "Face" } else { "Hand" };
        let model = folder
            .join("models")
            .join(format!("{}_landmarker.task", kind.to_lowercase()));
        let bytes = std::fs::read(model).map_err(|e| e.to_string())?;
        if bytes.is_empty() || bytes.len() > 64_000_000 {
            return Err("Bad model size".into());
        }
        // Both task option structs place the callbacks at the same aligned offset on x64.
        unsafe {
            let library =
                Library::new(folder.join("libmediapipe.dll")).map_err(|e| e.to_string())?;
            macro_rules! sym {
                ($name:expr) => {
                    *library.get($name.as_bytes()).map_err(|e| e.to_string())?
                };
            }
            let create: Create = sym!(format!("Mp{kind}LandmarkerCreate"));
            let image: Image = sym!("MpImageCreateFromUint8Data");
            let detect: Detect = sym!(format!("Mp{kind}LandmarkerDetectForVideo"));
            let free_image: Free = sym!("MpImageFree");
            let free_result: Free = sym!(format!("Mp{kind}LandmarkerCloseResult"));
            let free_error: Free = sym!("MpErrorFree");
            let end: End = sym!(format!("Mp{kind}LandmarkerClose"));
            let mut opts: Options = std::mem::zeroed();
            opts.base.buffer = bytes.as_ptr();
            opts.base.len = bytes.len() as u32;
            opts.base.fd = -1;
            opts.base.threads = match crate::edition() {
                "Lite" => 1,
                "Pro" => 3,
                _ => 2,
            };
            opts.base.xnn = 1;
            opts.mode = 2;
            opts.count = 2;
            opts.detect = if face { 0.56 } else { 0.38 };
            opts.presence = if face { 0.65 } else { 0.40 };
            opts.track = 0.4;
            let (mut handle, mut err) = (null_mut(), null_mut());
            if create(&opts, &mut handle, &mut err) != 0 || handle.is_null() {
                return Err(error(err, free_error));
            }
            Ok(Self {
                handle,
                face,
                image,
                detect,
                free_image,
                free_result,
                free_error,
                end,
                _weights: bytes,
                _library: library,
            })
        }
    }
    pub fn run(
        &mut self,
        bytes: &[u8],
        w: usize,
        h: usize,
        stamp: i64,
    ) -> Result<Vec<Vec<[f32; 3]>>, String> {
        if w == 0 || h == 0 || w > 4096 || h > 4096 || bytes.len() != w * h * 3 {
            return Err("Invalid RGB frame".into());
        }
        unsafe {
            let (mut image, mut err) = (null_mut(), null_mut());
            if (self.image)(
                1,
                w as i32,
                h as i32,
                bytes.as_ptr(),
                bytes.len() as i32,
                &mut image,
                &mut err,
            ) != 0
            {
                return Err(error(err, self.free_error));
            }
            let mut result: Results = std::mem::zeroed();
            let status =
                (self.detect)(self.handle, image, null_mut(), stamp, &mut result, &mut err);
            (self.free_image)(image);
            if status != 0 {
                return Err(error(err, self.free_error));
            }
            let lists = &result.0[if self.face { 0 } else { 1 }];
            let mut out = vec![];
            let expected = if self.face { 478 } else { 21 };
            let mut valid = lists.n <= 2 && (lists.n == 0 || !lists.ptr.is_null());
            if valid {
                for i in 0..lists.n as usize {
                    let list = &*lists.ptr.add(i);
                    if list.n != expected || list.ptr.is_null() {
                        valid = false;
                        break;
                    }
                    let points = std::slice::from_raw_parts(list.ptr, list.n as usize);
                    if points
                        .iter()
                        .any(|p| !p.x.is_finite() || !p.y.is_finite() || !p.z.is_finite())
                    {
                        valid = false;
                        break;
                    }
                    out.push(points.iter().map(|p| [p.x, p.y, p.z]).collect());
                }
            }
            (self.free_result)((&mut result as *mut Results).cast());
            if !valid {
                return Err("Invalid landmark result".into());
            }
            Ok(out)
        }
    }
}
impl Drop for Tracker {
    fn drop(&mut self) {
        unsafe {
            let mut err = null_mut();
            (self.end)(self.handle, &mut err);
            if !err.is_null() {
                (self.free_error)(err)
            }
        }
    }
}

#[derive(Default)]
pub struct Slots([Option<(i64, [egui::Vec2; 5], egui::Vec2)>; 2]);
use eframe::egui;
impl Slots {
    pub fn update(&mut self, hands: &[Vec<[f32; 3]>], time: i64) -> [f32; 84] {
        let mut raw = [-1.; 84];
        let mut ids = [0, 1];
        let palms: Vec<_> = hands
            .iter()
            .map(|p| [0, 5, 9, 13, 17].map(|i| egui::vec2(p[i][0], p[i][1] * 0.5625)))
            .collect();
        let cost = |slot: usize, id: usize| {
            let Some(p) = palms.get(id) else { return 0. };
            let Some((t, last, v)) = self.0[slot].filter(|a| time - a.0 <= 240) else {
                return 0.18;
            };
            let shift = v * ((time - t).clamp(0, 115) as f32);
            ((0..5)
                .map(|i| (p[i] - last[i] - shift).length())
                .sum::<f32>()
                / 5.)
                .min(0.30)
        };
        if cost(0, 1) + cost(1, 0) + 0.016 < cost(0, 0) + cost(1, 1) {
            ids.reverse()
        }
        for (slot, id) in ids.into_iter().enumerate() {
            let Some(p) = palms.get(id) else { continue };
            let mut speed = egui::Vec2::ZERO;
            if let Some((t, last, v)) = self.0[slot].filter(|a| (1..=150).contains(&(time - a.0))) {
                let drift = (0..5)
                    .map(|i| p[i] - last[i])
                    .fold(egui::Vec2::ZERO, |a, b| a + b)
                    / (5. * (time - t).max(12) as f32);
                if drift.length() < 0.004 {
                    speed = 0.68 * drift + 0.32 * v;
                }
            }
            self.0[slot] = Some((time, *p, speed));
            for (i, xyz) in hands[id].iter().enumerate() {
                raw[slot * 42 + i * 2..slot * 42 + i * 2 + 2].copy_from_slice(&xyz[..2])
            }
        }
        raw
    }
}
#[test]
fn reversed_and_missing() {
    let mut s = Slots::default();
    let a = vec![[0.2, 0.5, 0.]; 21];
    let b = vec![[0.8, 0.5, 0.]; 21];
    s.update(&[a.clone(), b.clone()], 1);
    assert_eq!(s.update(&[b.clone(), a], 34)[0], 0.2);
    assert_eq!(s.update(&[b], 67)[42], 0.8);
    assert_eq!(s.update(&[], 100), [-1.; 84]);
}
#[test]
#[ignore]
fn models() {
    let base = std::path::PathBuf::from(std::env::var_os("NATIVE_DATA").unwrap());
    for face in [false, true] {
        let mut tracker = Tracker::new(&base, face).unwrap();
        assert!(
            tracker
                .run(&vec![0; 960 * 540 * 3], 960, 540, 1)
                .unwrap()
                .is_empty()
        );
        if !face {
            let path = std::path::PathBuf::from(std::env::var_os("FIXTURES").unwrap());
            for (i, name) in ["pointing_up", "right_hands", "fist"].iter().enumerate() {
                let rgb = image::open(path.join(format!("{name}.jpg")))
                    .unwrap()
                    .to_rgb8();
                let mut count = 0;
                for j in 0..4 {
                    count = tracker
                        .run(
                            &rgb,
                            rgb.width() as usize,
                            rgb.height() as usize,
                            100 + i as i64 * 200 + j * 33,
                        )
                        .unwrap()
                        .len();
                }
                println!("{name}: {count}");
                assert!(count >= 1);
            }
        }
    }
}
