//! Windows Media Foundation capture. Keep at most one waiting frame.
use std::{
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Instant,
};
use windows::Win32::{
    Media::MediaFoundation::*,
    System::{Com::CoTaskMemFree, WinRT::*},
};
type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
const STREAM: u32 = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
struct Source(IMFMediaSource);
impl Drop for Source {
    fn drop(&mut self) {
        unsafe {
            let _ = self.0.Shutdown();
        }
    }
}
struct Apartment;
impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe {
            let _ = MFShutdown();
            RoUninitialize();
        }
    }
}
fn rgb(bytes: &[u8], w: usize, h: usize, stride: i32, nv12: bool) -> Option<Vec<u8>> {
    let pitch = stride.unsigned_abs() as usize;
    if !(32..=8192).contains(&w)
        || !(32..=8192).contains(&h)
        || pitch < if nv12 { w } else { w * 4 }
        || bytes.len() < pitch * (if nv12 { h + h.div_ceil(2) } else { h })
        || nv12 && (w % 2 != 0 || h % 2 != 0)
    {
        return None;
    }
    let cw = w.min(h * 16 / 9);
    let ch = h.min(w * 9 / 16);
    let mut out = vec![0u8; 960 * 540 * 3];
    for (j, row) in out.chunks_exact_mut(960 * 3).enumerate() {
        let y = (h - ch) / 2 + j * ch / 540;
        for (i, p) in row.chunks_exact_mut(3).enumerate() {
            let x = (w - cw) / 2 + (959 - i) * cw / 960;
            if nv12 {
                let l = 298 * (bytes[y * pitch + x] as i32 - 16);
                let a = (h + y / 2) * pitch + (x & !1);
                let u = bytes[a] as i32 - 128;
                let v = bytes[a + 1] as i32 - 128;
                let channel = |c: i32| ((l + c + 128) >> 8).clamp(0, 255) as u8;
                p.copy_from_slice(&[
                    channel(409 * v),
                    channel(-100 * u - 208 * v),
                    channel(516 * u),
                ]);
            } else {
                let a = (if stride < 0 { h - y - 1 } else { y }) * pitch + x * 4;
                p.copy_from_slice(&[bytes[a + 2], bytes[a + 1], bytes[a]]);
            }
        }
    }
    Some(out)
}
pub type Latest = Arc<Mutex<Option<(Instant, Vec<u8>)>>>;
pub fn run(
    index: usize,
    rate: u32,
    stop: Arc<AtomicBool>,
    slot: Latest,
    tx: std::sync::mpsc::SyncSender<()>,
) -> Result<()> {
    unsafe {
        RoInitialize(RO_INIT_MULTITHREADED)?;
        MFStartup(MF_VERSION, MFSTARTUP_FULL)?;
        let _init = Apartment;
        let mut attrs = None;
        MFCreateAttributes(&mut attrs, 2)?;
        let attrs = attrs.unwrap();
        attrs.SetGUID(
            &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE,
            &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_GUID,
        )?;
        let mut list = std::ptr::null_mut();
        let mut count = 0;
        MFEnumDeviceSources(&attrs, &mut list, &mut count)?;
        if count == 0 || list.is_null() {
            return Err("No webcam".into());
        }
        let devices = std::slice::from_raw_parts_mut(list, count as usize);
        let selected = devices.get_mut(index).and_then(Option::take);
        for d in devices {
            drop(d.take());
        }
        CoTaskMemFree(Some(list.cast()));
        let activate = selected.ok_or("Invalid camera index")?;
        let source = Source(activate.ActivateObject()?);
        attrs.SetUINT32(&MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING, 1)?;
        let reader = MFCreateSourceReaderFromMediaSource(&source.0, &attrs)?;
        let mut modes = Vec::new();
        for n in 0..256 {
            let Ok(t) = reader.GetNativeMediaType(STREAM, n) else {
                break;
            };
            let size = t.GetUINT64(&MF_MT_FRAME_SIZE).unwrap_or(0);
            let (w, h) = ((size >> 32) as u32, size as u32);
            let ratio = t.GetUINT64(&MF_MT_FRAME_RATE).unwrap_or(0);
            let fps = (ratio >> 32) as f32 / (ratio as u32).max(1) as f32;
            if w < 320 || h < 240 || fps < 1. {
                continue;
            }
            let native = t.GetGUID(&MF_MT_SUBTYPE)? == MFVideoFormat_NV12;
            let score = (fps - rate as f32).abs() * 20.
                + (w as f32 - 1280.).abs() / 32.
                + if native { 0. } else { 5. };
            modes.push((score, t, native))
        }
        modes.sort_by(|a, b| a.0.total_cmp(&b.0));
        for (_, t, native) in modes {
            if reader.SetCurrentMediaType(STREAM, None, &t).is_err() {
                continue;
            }
            if native {
                break;
            }
            let rgb = MFCreateMediaType()?;
            rgb.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
            rgb.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_RGB32)?;
            if reader.SetCurrentMediaType(STREAM, None, &rgb).is_ok() {
                break;
            }
        }
        let format = reader.GetCurrentMediaType(STREAM)?;
        let size = format.GetUINT64(&MF_MT_FRAME_SIZE)?;
        let (w, h) = ((size >> 32) as usize, size as u32 as usize);
        let kind = format.GetGUID(&MF_MT_SUBTYPE)?;
        let nv12 = kind == MFVideoFormat_NV12;
        if !nv12 && kind != MFVideoFormat_RGB32 {
            return Err("Unsupported camera format".into());
        }
        let stride = format.GetUINT32(&MF_MT_DEFAULT_STRIDE).unwrap_or(if nv12 {
            w as u32
        } else {
            w as u32 * 4
        }) as i32;
        let mut next = Instant::now();
        while !stop.load(Ordering::Acquire) {
            let mut sample = None;
            let mut flags = 0;
            reader.ReadSample(STREAM, 0, None, Some(&mut flags), None, Some(&mut sample))?;
            if flags & 0x23 != 0 {
                break;
            }
            let Some(sample) = sample else { continue };
            let time = Instant::now();
            if time < next {
                continue;
            }
            let step = std::time::Duration::from_secs_f64(1. / rate as f64);
            next = if time.duration_since(next) > step {
                time + step * 8 / 10
            } else {
                next + step
            };
            let buffer = sample.ConvertToContiguousBuffer()?;
            let mut ptr = std::ptr::null_mut();
            let mut len = 0;
            buffer.Lock(&mut ptr, None, Some(&mut len))?;
            let data = if ptr.is_null() {
                None
            } else {
                rgb(
                    std::slice::from_raw_parts(ptr, len as usize),
                    w,
                    h,
                    stride,
                    nv12,
                )
            };
            buffer.Unlock()?;
            slot.lock()
                .unwrap()
                .replace((time, data.ok_or("Invalid webcam frame")?));
            if let Err(std::sync::mpsc::TrySendError::Disconnected(_)) = tx.try_send(()) {
                break;
            }
        }
        Ok(())
    }
}
#[test]
fn mirrored() {
    let mut frame = vec![0; 64 * 36 * 4];
    frame[63 * 4..64 * 4].copy_from_slice(&[1, 2, 3, 4]);
    assert_eq!(&rgb(&frame, 64, 36, 256, false).unwrap()[..3], &[3, 2, 1]);
    assert!(rgb(&[], 1920, 1080, 1920, true).is_none());
}
#[test]
#[ignore]
fn live_capture() {
    let slot: Latest = Default::default();
    let stop = Arc::new(AtomicBool::new(false));
    let (tx, rx) = std::sync::mpsc::sync_channel(1);
    let (s, q) = (stop.clone(), slot.clone());
    let thread = std::thread::spawn(move || run(0, 60, s, q, tx).map_err(|e| e.to_string()));
    let mut times = vec![];
    for _ in 0..61 {
        if rx.recv_timeout(std::time::Duration::from_secs(8)).is_err() {
            break;
        }
        if let Some((t, bytes)) = slot.lock().unwrap().take() {
            assert_eq!(bytes.len(), 960 * 540 * 3);
            times.push(t);
        }
    }
    stop.store(true, Ordering::Release);
    thread.join().unwrap().unwrap();
    assert!(times.len() >= 30);
    println!(
        "{} frames, {:.1} fps; no images saved",
        times.len(),
        (times.len() - 1) as f32 / times.last().unwrap().duration_since(times[0]).as_secs_f32()
    );
}
