use crate::speech::Result;
use libloading::os::windows::{
    LOAD_LIBRARY_SEARCH_DEFAULT_DIRS, LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR, Library,
};
use std::{
    ffi::{CString, c_char, c_void},
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc,
    },
    thread,
    time::Duration,
};
use windows::{Win32::Media::Audio::*, core::PSTR};

// Layouts from sherpa-onnx v1.13.8 c-api.h, Copyright Xiaomi Corporation,
// licensed under Apache-2.0.
#[repr(C)]
struct SherpaOnnxOfflineTtsVitsModelConfig {
    model: *const c_char,
    lexicon: *const c_char,
    tokens: *const c_char,
    data_dir: *const c_char,
    noise_scale: f32,
    noise_scale_w: f32,
    length_scale: f32,
    dict_dir: *const c_char,
}
#[repr(C)]
struct SherpaOnnxOfflineTtsMatchaModelConfig {
    acoustic_model: *const c_char,
    vocoder: *const c_char,
    lexicon: *const c_char,
    tokens: *const c_char,
    data_dir: *const c_char,
    noise_scale: f32,
    length_scale: f32,
    dict_dir: *const c_char,
}
#[repr(C)]
struct SherpaOnnxOfflineTtsKokoroModelConfig {
    model: *const c_char,
    voices: *const c_char,
    tokens: *const c_char,
    data_dir: *const c_char,
    length_scale: f32,
    dict_dir: *const c_char,
    lexicon: *const c_char,
    lang: *const c_char,
}
#[repr(C)]
struct SherpaOnnxOfflineTtsKittenModelConfig {
    model: *const c_char,
    voices: *const c_char,
    tokens: *const c_char,
    data_dir: *const c_char,
    length_scale: f32,
}
#[repr(C)]
struct SherpaOnnxOfflineTtsZipvoiceModelConfig {
    tokens: *const c_char,
    encoder: *const c_char,
    decoder: *const c_char,
    vocoder: *const c_char,
    data_dir: *const c_char,
    lexicon: *const c_char,
    feat_scale: f32,
    t_shift: f32,
    target_rms: f32,
    guidance_scale: f32,
}
#[repr(C)]
struct SherpaOnnxOfflineTtsPocketModelConfig {
    lm_flow: *const c_char,
    lm_main: *const c_char,
    encoder: *const c_char,
    decoder: *const c_char,
    text_conditioner: *const c_char,
    vocab_json: *const c_char,
    token_scores_json: *const c_char,
    voice_embedding_cache_capacity: i32,
}
#[repr(C)]
struct SherpaOnnxOfflineTtsSupertonicModelConfig {
    duration_predictor: *const c_char,
    text_encoder: *const c_char,
    vector_estimator: *const c_char,
    vocoder: *const c_char,
    tts_json: *const c_char,
    unicode_indexer: *const c_char,
    voice_style: *const c_char,
}
#[repr(C)]
struct SherpaOnnxOfflineTtsModelConfig {
    vits: SherpaOnnxOfflineTtsVitsModelConfig,
    num_threads: i32,
    debug: i32,
    provider: *const c_char,
    matcha: SherpaOnnxOfflineTtsMatchaModelConfig,
    kokoro: SherpaOnnxOfflineTtsKokoroModelConfig,
    kitten: SherpaOnnxOfflineTtsKittenModelConfig,
    zipvoice: SherpaOnnxOfflineTtsZipvoiceModelConfig,
    pocket: SherpaOnnxOfflineTtsPocketModelConfig,
    supertonic: SherpaOnnxOfflineTtsSupertonicModelConfig,
}
#[repr(C)]
struct SherpaOnnxOfflineTtsConfig {
    model: SherpaOnnxOfflineTtsModelConfig,
    rule_fsts: *const c_char,
    max_num_sentences: i32,
    rule_fars: *const c_char,
    silence_scale: f32,
}

#[repr(C)]
struct Audio {
    samples: *const f32,
    n: i32,
    sample_rate: i32,
}
type Create = unsafe extern "C" fn(*const SherpaOnnxOfflineTtsConfig) -> *const c_void;
type Generate = unsafe extern "C" fn(*const c_void, *const c_char, i32, f32) -> *const Audio;
type FreeAudio = unsafe extern "C" fn(*const Audio);
type Destroy = unsafe extern "C" fn(*const c_void);
struct Engine {
    _library: Library,
    engine: *const c_void,
    generate: Generate,
    free_audio: FreeAudio,
    destroy: Destroy,
}
impl Engine {
    fn new(root: &Path) -> Result<Self> {
        let path = |name: &str| CString::new(root.join(name).to_string_lossy().as_bytes());
        let model = path("model.onnx")?;
        let voices = path("voices.bin")?;
        let tokens = path("tokens.txt")?;
        let data = path("espeak-ng-data")?;
        let lexicon = path("lexicon-gb-en.txt")?;
        let mut cfg: SherpaOnnxOfflineTtsConfig = unsafe { std::mem::zeroed() };
        cfg.model.kokoro.model = model.as_ptr();
        cfg.model.kokoro.voices = voices.as_ptr();
        cfg.model.kokoro.tokens = tokens.as_ptr();
        cfg.model.kokoro.data_dir = data.as_ptr();
        cfg.model.kokoro.lexicon = lexicon.as_ptr();
        cfg.model.kokoro.lang = c"en".as_ptr();
        cfg.model.kokoro.length_scale = 1.;
        cfg.model.num_threads = match crate::edition() {
            "Lite" => 2,
            "Standard" => 4,
            _ => 8,
        };
        cfg.model.provider = c"cpu".as_ptr();
        cfg.max_num_sentences = 1;
        cfg.silence_scale = 0.2;
        unsafe {
            let library = Library::load_with_flags(
                root.join("sherpa-onnx-c-api.dll"),
                LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_DEFAULT_DIRS,
            )?;
            let create = *library.get::<Create>(b"SherpaOnnxCreateOfflineTts")?;
            let generate = *library.get::<Generate>(b"SherpaOnnxOfflineTtsGenerate")?;
            let free_audio =
                *library.get::<FreeAudio>(b"SherpaOnnxDestroyOfflineTtsGeneratedAudio")?;
            let destroy = *library.get::<Destroy>(b"SherpaOnnxDestroyOfflineTts")?;
            let engine = create(&cfg);
            if engine.is_null() {
                return Err("Kokoro engine initialization failed".into());
            }
            Ok(Self {
                _library: library,
                engine,
                generate,
                free_audio,
                destroy,
            })
        }
    }
    fn render(&self, text: &str) -> Result<(Vec<i16>, u32)> {
        let text = CString::new(
            text.replace("\0", " ")
                .replace(", Sir", " Sir")
                .replace(", sir", " sir"),
        )?;
        unsafe {
            let p = (self.generate)(self.engine, text.as_ptr(), 26, 1.);
            if p.is_null() {
                return Err("Kokoro returned no audio".into());
            }
            let audio = &*p;
            let rate = audio.sample_rate;
            let result = if audio.samples.is_null()
                || !(1..=12_000_000).contains(&audio.n)
                || !(8000..=96000).contains(&rate)
            {
                Err("Invalid Kokoro audio".into())
            } else {
                let pcm = std::slice::from_raw_parts(audio.samples, audio.n as usize);
                let peak = pcm.iter().fold(0_f32, |p, x| p.max(x.abs())).max(0.01);
                let gain = (0.90 / peak).min(1.);
                let fade = (rate as usize * 6 / 1000).min(pcm.len() / 2);
                Ok((
                    pcm.iter()
                        .enumerate()
                        .map(|(i, x)| {
                            let ramp = if fade > 0 {
                                (i.min(pcm.len() - 1 - i) as f32 / fade as f32).min(1.)
                            } else {
                                1.
                            };
                            (x * gain * ramp * 32767.).clamp(-32767., 32767.) as i16
                        })
                        .collect(),
                    rate as u32,
                ))
            };
            (self.free_audio)(p);
            result
        }
    }
}
impl Drop for Engine {
    fn drop(&mut self) {
        unsafe { (self.destroy)(self.engine) }
    }
}

fn play(mut pcm: Vec<i16>, rate: u32, serial: &AtomicU64, id: u64) -> Result<()> {
    let format = WAVEFORMATEX {
        wFormatTag: 1,
        nChannels: 1,
        nSamplesPerSec: rate,
        nAvgBytesPerSec: rate * 2,
        nBlockAlign: 2,
        wBitsPerSample: 16,
        cbSize: 0,
    };
    let mut device = HWAVEOUT::default();
    let mut header = WAVEHDR {
        lpData: PSTR(pcm.as_mut_ptr().cast()),
        dwBufferLength: (pcm.len() * 2) as u32,
        ..Default::default()
    };
    let size = std::mem::size_of::<WAVEHDR>() as u32;
    unsafe {
        if waveOutOpen(
            Some(&mut device),
            WAVE_MAPPER,
            &format,
            None,
            None,
            CALLBACK_NULL,
        ) != 0
        {
            return Err("Cannot open speaker".into());
        }
        let result = if waveOutPrepareHeader(device, &mut header, size) != 0 {
            Err("Cannot prepare speaker buffer".into())
        } else {
            let rc = waveOutWrite(device, &mut header, size);
            if rc == 0 {
                while std::ptr::addr_of!(header.dwFlags).read_volatile() & WHDR_DONE == 0
                    && serial.load(Ordering::Acquire) == id
                {
                    thread::sleep(Duration::from_millis(12));
                }
            }
            waveOutReset(device);
            waveOutUnprepareHeader(device, &mut header, size);
            if rc == 0 {
                Ok(())
            } else {
                Err("Cannot play speech".into())
            }
        };
        waveOutClose(device);
        result
    }
}
pub struct Voice {
    tx: mpsc::Sender<(u64, String)>,
    serial: Arc<AtomicU64>,
    playing: Arc<AtomicBool>,
}
impl Voice {
    pub fn new(core: crate::assistant::Assistant) -> Result<Self> {
        let root = crate::folder().join("Voice");
        if !root.join("model.onnx").is_file() {
            return Err("Bundled voice missing".into());
        }
        let (tx, rx) = mpsc::channel::<(u64, String)>();
        let serial = Arc::new(AtomicU64::new(0));
        let playing = Arc::new(AtomicBool::new(false));
        let (worker_serial, worker_playing) = (serial.clone(), playing.clone());
        thread::Builder::new()
            .name("JARVIS Kokoro".into())
            .spawn(move || {
                let mut engine = Engine::new(&root).ok();
                if let Some(engine) = &engine {
                    let _ = engine.render("Ready, Sir.");
                }
                while let Ok((id, text)) = rx.recv() {
                    if worker_serial.load(Ordering::Acquire) != id {
                        continue;
                    }
                    let result = (|| -> Result<()> {
                        if engine.is_none() {
                            engine = Some(Engine::new(&root)?);
                        }
                        let (pcm, rate) = engine.as_ref().unwrap().render(&text)?;
                        if worker_serial.load(Ordering::Acquire) == id {
                            // 48 kHz is accepted by more virtual Windows audio endpoints.
                            if rate == 24000 {
                                let upsampled = pcm
                                    .iter()
                                    .zip(pcm.iter().skip(1).chain(pcm.last()))
                                    .flat_map(|(&a, &b)| {
                                        [a, ((i32::from(a) + i32::from(b)) / 2) as i16]
                                    })
                                    .collect();
                                play(upsampled, 48000, &worker_serial, id)?;
                            } else {
                                play(pcm, rate, &worker_serial, id)?;
                            }
                        }
                        Ok(())
                    })();
                    if worker_serial.load(Ordering::Acquire) == id {
                        if let Err(error) = result {
                            core.emit("notice", format!("JARVIS audio failed. {error}"));
                        }
                        worker_playing.store(false, Ordering::Release)
                    }
                }
            })?;
        Ok(Self {
            tx,
            serial,
            playing,
        })
    }
    pub fn say(&self, text: &str) -> Result<()> {
        let id = self.serial.fetch_add(1, Ordering::AcqRel) + 1;
        self.playing.store(true, Ordering::Release);
        if self.tx.send((id, text.to_owned())).is_err() {
            self.playing.store(false, Ordering::Release);
            return Err("Voice stopped".into());
        }
        Ok(())
    }
    pub fn stop(&self) {
        self.serial.fetch_add(1, Ordering::AcqRel);
        self.playing.store(false, Ordering::Release);
    }
    pub fn playing(&self) -> bool {
        self.playing.load(Ordering::Acquire)
    }
}
impl Drop for Voice {
    fn drop(&mut self) {
        self.stop();
    }
}
#[test]
#[ignore = "loads the packaged Kokoro model"]
fn bundled_voice() {
    let root = std::path::PathBuf::from(std::env::var_os("TEST_VOICE").unwrap());
    let engine = Engine::new(&root).unwrap();
    let (pcm, rate) = engine
        .render("Good afternoon, Sir. How can I help you today?")
        .unwrap();
    assert!(pcm.len() > rate as usize && pcm.iter().any(|x| x.abs() > 1200));
    println!("Generated {} samples at {} Hz", pcm.len(), rate);
}

pub fn probe(root: &Path) -> Result<()> {
    let engine = Engine::new(root)?;
    let (pcm, rate) = engine.render("Good afternoon, Sir.")?;
    if pcm.len() < rate as usize / 2 || !pcm.iter().any(|x| x.unsigned_abs() > 1000) {
        return Err("Bundled voice returned invalid audio".into());
    }
    Ok(())
}
