use crate::speech::Result;
use libloading::os::windows::{
    LOAD_LIBRARY_SEARCH_DEFAULT_DIRS, LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR, Library,
};
use std::{
    ffi::{CString, c_char, c_void},
    path::Path,
};

// Layouts from sherpa-onnx v1.13.8 c-api.h, Copyright Xiaomi Corporation, Apache-2.0.
#[repr(C)]
struct SherpaOnnxFeatureConfig {
    sample_rate: i32,
    feature_dim: i32,
}
#[repr(C)]
struct SherpaOnnxOnlineTransducerModelConfig {
    encoder: *const c_char,
    decoder: *const c_char,
    joiner: *const c_char,
}
#[repr(C)]
struct SherpaOnnxOnlineParaformerModelConfig {
    encoder: *const c_char,
    decoder: *const c_char,
}
#[repr(C)]
struct SherpaOnnxOnlineZipformer2CtcModelConfig {
    model: *const c_char,
}
#[repr(C)]
struct SherpaOnnxOnlineNemoCtcModelConfig {
    model: *const c_char,
}
#[repr(C)]
struct SherpaOnnxOnlineToneCtcModelConfig {
    model: *const c_char,
}
#[repr(C)]
struct SherpaOnnxOnlineModelConfig {
    transducer: SherpaOnnxOnlineTransducerModelConfig,
    paraformer: SherpaOnnxOnlineParaformerModelConfig,
    zipformer2_ctc: SherpaOnnxOnlineZipformer2CtcModelConfig,
    tokens: *const c_char,
    num_threads: i32,
    provider: *const c_char,
    debug: i32,
    model_type: *const c_char,
    modeling_unit: *const c_char,
    bpe_vocab: *const c_char,
    tokens_buf: *const c_char,
    tokens_buf_size: i32,
    nemo_ctc: SherpaOnnxOnlineNemoCtcModelConfig,
    t_one_ctc: SherpaOnnxOnlineToneCtcModelConfig,
}
#[repr(C)]
struct SherpaOnnxKeywordSpotterConfig {
    feat_config: SherpaOnnxFeatureConfig,
    model_config: SherpaOnnxOnlineModelConfig,
    max_active_paths: i32,
    num_trailing_blanks: i32,
    keywords_score: f32,
    keywords_threshold: f32,
    keywords_file: *const c_char,
    keywords_buf: *const c_char,
    keywords_buf_size: i32,
}

type Handle = *const c_void;
type Create = unsafe extern "C" fn(*const SherpaOnnxKeywordSpotterConfig) -> Handle;
type Stream = unsafe extern "C" fn(Handle) -> Handle;
type Destroy = unsafe extern "C" fn(Handle);
type Ready = unsafe extern "C" fn(Handle, Handle) -> i32;
type Decode = unsafe extern "C" fn(Handle, Handle);
type Accept = unsafe extern "C" fn(Handle, i32, *const f32, i32);
type Get = unsafe extern "C" fn(Handle, Handle) -> *const KeywordResult;
type Free = unsafe extern "C" fn(*const KeywordResult);

#[repr(C)]
struct KeywordResult {
    keyword: *const c_char,
}

pub struct Spotter {
    _library: Library,
    engine: Handle,
    stream: Handle,
    ready: Ready,
    decode: Decode,
    reset: Decode,
    accept: Accept,
    result: Get,
    free: Free,
    destroy_stream: Destroy,
    destroy_engine: Destroy,
}

impl Spotter {
    pub fn new(voice: &Path) -> Result<Self> {
        let root = voice.join("Wake");
        let path = |name: &str| CString::new(root.join(name).to_string_lossy().as_bytes());
        let encoder = path("encoder.onnx")?;
        let decoder = path("decoder.onnx")?;
        let joiner = path("joiner.onnx")?;
        let tokens = path("tokens.txt")?;
        let keywords = path("keywords.txt")?;
        if ![
            "encoder.onnx",
            "decoder.onnx",
            "joiner.onnx",
            "tokens.txt",
            "keywords.txt",
        ]
        .iter()
        .all(|name| root.join(name).is_file())
        {
            return Err("Offline wake model missing".into());
        }
        let mut cfg: SherpaOnnxKeywordSpotterConfig = unsafe { std::mem::zeroed() };
        cfg.feat_config.sample_rate = 16000;
        cfg.feat_config.feature_dim = 80;
        cfg.model_config.transducer.encoder = encoder.as_ptr();
        cfg.model_config.transducer.decoder = decoder.as_ptr();
        cfg.model_config.transducer.joiner = joiner.as_ptr();
        cfg.model_config.tokens = tokens.as_ptr();
        cfg.model_config.provider = c"cpu".as_ptr();
        cfg.model_config.num_threads = 1;
        cfg.model_config.model_type = c"zipformer2".as_ptr();
        cfg.max_active_paths = 8;
        cfg.num_trailing_blanks = 1;
        cfg.keywords_score = 1.5;
        cfg.keywords_threshold = 0.18;
        cfg.keywords_file = keywords.as_ptr();
        unsafe {
            let library = Library::load_with_flags(
                voice.join("sherpa-onnx-c-api.dll"),
                LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_DEFAULT_DIRS,
            )?;
            let create = *library.get::<Create>(b"SherpaOnnxCreateKeywordSpotter")?;
            let create_stream = *library.get::<Stream>(b"SherpaOnnxCreateKeywordStream")?;
            let destroy_engine = *library.get::<Destroy>(b"SherpaOnnxDestroyKeywordSpotter")?;
            let destroy_stream = *library.get::<Destroy>(b"SherpaOnnxDestroyOnlineStream")?;
            let accept = *library.get::<Accept>(b"SherpaOnnxOnlineStreamAcceptWaveform")?;
            let ready = *library.get::<Ready>(b"SherpaOnnxIsKeywordStreamReady")?;
            let decode = *library.get::<Decode>(b"SherpaOnnxDecodeKeywordStream")?;
            let reset = *library.get::<Decode>(b"SherpaOnnxResetKeywordStream")?;
            let result = *library.get::<Get>(b"SherpaOnnxGetKeywordResult")?;
            let free = *library.get::<Free>(b"SherpaOnnxDestroyKeywordResult")?;
            let engine = create(&cfg);
            if engine.is_null() {
                return Err("Offline wake model could not start".into());
            }
            let stream = create_stream(engine);
            if stream.is_null() {
                destroy_engine(engine);
                return Err("Offline wake stream could not start".into());
            }
            Ok(Self {
                _library: library,
                engine,
                stream,
                ready,
                decode,
                reset,
                accept,
                result,
                free,
                destroy_stream,
                destroy_engine,
            })
        }
    }

    pub fn reset(&mut self) {
        unsafe { (self.reset)(self.engine, self.stream) }
    }

    pub fn receive(&mut self, pcm: &[i16; 640]) -> bool {
        let samples = pcm.map(|sample| f32::from(sample) / 32768.);
        unsafe {
            (self.accept)(self.stream, 16000, samples.as_ptr(), samples.len() as i32);
            while (self.ready)(self.engine, self.stream) != 0 {
                (self.decode)(self.engine, self.stream);
                let result = (self.result)(self.engine, self.stream);
                if let Some(value) = result.as_ref() {
                    let matched = !value.keyword.is_null() && *value.keyword != 0;
                    (self.free)(result);
                    if matched {
                        self.reset();
                        return true;
                    }
                }
            }
        }
        false
    }
}
impl Drop for Spotter {
    fn drop(&mut self) {
        unsafe {
            (self.destroy_stream)(self.stream);
            (self.destroy_engine)(self.engine);
        }
    }
}

#[test]
#[ignore = "uses the packaged offline keyword spotter"]
fn wakes_from_generated_english() {
    let dir = std::env::var_os("TEST_VOICE").unwrap();
    let mut spotter = Spotter::new(Path::new(&dir)).unwrap();
    let _apartment = crate::speech::Apartment::init().unwrap();
    for phrase in ["Hey Jarvis", "Hello Jarvis", "Hi Jarvis", "Jarvis"] {
        let audio = crate::speech::Voice::new()
            .unwrap()
            .synthesize(phrase)
            .unwrap();
        let levels: Vec<i16> = std::iter::repeat_n(0, 3200)
            .chain(audio)
            .chain(std::iter::repeat_n(0, 12800))
            .collect();
        let matched = levels
            .chunks_exact(640)
            .any(|chunk| spotter.receive(chunk.try_into().unwrap()));
        assert!(matched, "Did not detect {phrase}");
        spotter.reset();
    }
    let audio = crate::speech::Voice::new()
        .unwrap()
        .synthesize("The weather looks good today.")
        .unwrap();
    assert!(
        !audio
            .chunks_exact(640)
            .any(|chunk| spotter.receive(chunk.try_into().unwrap()))
    );
}

// Give quiet input headroom without raising the level of normal speech.
pub fn normalized_block(pcm: &[i16; 640], level: f32) -> [i16; 640] {
    let gain = if level > 0.0007 {
        (0.025 / level).clamp(1., 6.)
    } else {
        1.
    };
    pcm.map(|sample| (f32::from(sample) * gain) as i16)
}
