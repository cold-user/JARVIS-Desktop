use crate::speech::Result;
use libloading::os::windows::{
    LOAD_LIBRARY_SEARCH_DEFAULT_DIRS, LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR, Library,
};
use std::{
    ffi::{CStr, CString, c_char, c_void},
    path::Path,
};

// Layouts from sherpa-onnx v1.13.8 c-api.h, Copyright Xiaomi Corporation, Apache-2.0.
#[repr(C)]
struct SherpaOnnxFeatureConfig {
    sample_rate: i32,
    feature_dim: i32,
}
#[repr(C)]
struct SherpaOnnxOfflineTransducerModelConfig {
    encoder: *const c_char,
    decoder: *const c_char,
    joiner: *const c_char,
}
#[repr(C)]
struct SherpaOnnxOfflineParaformerModelConfig {
    model: *const c_char,
}
#[repr(C)]
struct SherpaOnnxOfflineNemoEncDecCtcModelConfig {
    model: *const c_char,
}
#[repr(C)]
struct SherpaOnnxOfflineWhisperModelConfig {
    encoder: *const c_char,
    decoder: *const c_char,
    language: *const c_char,
    task: *const c_char,
    tail_paddings: i32,
    enable_token_timestamps: i32,
    enable_segment_timestamps: i32,
}
#[repr(C)]
struct SherpaOnnxOfflineTdnnModelConfig {
    model: *const c_char,
}
#[repr(C)]
struct SherpaOnnxOfflineSenseVoiceModelConfig {
    model: *const c_char,
    language: *const c_char,
    use_itn: i32,
}
#[repr(C)]
struct SherpaOnnxOfflineMoonshineModelConfig {
    preprocessor: *const c_char,
    encoder: *const c_char,
    uncached_decoder: *const c_char,
    cached_decoder: *const c_char,
    merged_decoder: *const c_char,
}
#[repr(C)]
struct SherpaOnnxOfflineFireRedAsrModelConfig {
    encoder: *const c_char,
    decoder: *const c_char,
}
#[repr(C)]
struct SherpaOnnxOfflineDolphinModelConfig {
    model: *const c_char,
}
#[repr(C)]
struct SherpaOnnxOfflineZipformerCtcModelConfig {
    model: *const c_char,
}
#[repr(C)]
struct SherpaOnnxOfflineCanaryModelConfig {
    encoder: *const c_char,
    decoder: *const c_char,
    src_lang: *const c_char,
    tgt_lang: *const c_char,
    use_pnc: i32,
}
#[repr(C)]
struct SherpaOnnxOfflineWenetCtcModelConfig {
    model: *const c_char,
}
#[repr(C)]
struct SherpaOnnxOfflineOmnilingualAsrCtcModelConfig {
    model: *const c_char,
}
#[repr(C)]
struct SherpaOnnxOfflineMedAsrCtcModelConfig {
    model: *const c_char,
}
#[repr(C)]
struct SherpaOnnxOfflineFunASRNanoModelConfig {
    encoder_adaptor: *const c_char,
    llm: *const c_char,
    embedding: *const c_char,
    tokenizer: *const c_char,
    system_prompt: *const c_char,
    user_prompt: *const c_char,
    max_new_tokens: i32,
    temperature: f32,
    top_p: f32,
    seed: i32,
    language: *const c_char,
    itn: i32,
    hotwords: *const c_char,
}
#[repr(C)]
struct SherpaOnnxOfflineFireRedAsrCtcModelConfig {
    model: *const c_char,
}
#[repr(C)]
struct SherpaOnnxOfflineQwen3ASRModelConfig {
    conv_frontend: *const c_char,
    encoder: *const c_char,
    decoder: *const c_char,
    tokenizer: *const c_char,
    max_total_len: i32,
    max_new_tokens: i32,
    temperature: f32,
    top_p: f32,
    seed: i32,
    hotwords: *const c_char,
}
#[repr(C)]
struct SherpaOnnxOfflineCohereTranscribeModelConfig {
    encoder: *const c_char,
    decoder: *const c_char,
    language: *const c_char,
    use_punct: i32,
    use_itn: i32,
}
#[repr(C)]
struct SherpaOnnxOfflineModelConfig {
    transducer: SherpaOnnxOfflineTransducerModelConfig,
    paraformer: SherpaOnnxOfflineParaformerModelConfig,
    nemo_ctc: SherpaOnnxOfflineNemoEncDecCtcModelConfig,
    whisper: SherpaOnnxOfflineWhisperModelConfig,
    tdnn: SherpaOnnxOfflineTdnnModelConfig,
    tokens: *const c_char,
    num_threads: i32,
    debug: i32,
    provider: *const c_char,
    model_type: *const c_char,
    modeling_unit: *const c_char,
    bpe_vocab: *const c_char,
    telespeech_ctc: *const c_char,
    sense_voice: SherpaOnnxOfflineSenseVoiceModelConfig,
    moonshine: SherpaOnnxOfflineMoonshineModelConfig,
    fire_red_asr: SherpaOnnxOfflineFireRedAsrModelConfig,
    dolphin: SherpaOnnxOfflineDolphinModelConfig,
    zipformer_ctc: SherpaOnnxOfflineZipformerCtcModelConfig,
    canary: SherpaOnnxOfflineCanaryModelConfig,
    wenet_ctc: SherpaOnnxOfflineWenetCtcModelConfig,
    omnilingual: SherpaOnnxOfflineOmnilingualAsrCtcModelConfig,
    medasr: SherpaOnnxOfflineMedAsrCtcModelConfig,
    funasr_nano: SherpaOnnxOfflineFunASRNanoModelConfig,
    fire_red_asr_ctc: SherpaOnnxOfflineFireRedAsrCtcModelConfig,
    qwen3_asr: SherpaOnnxOfflineQwen3ASRModelConfig,
    cohere_transcribe: SherpaOnnxOfflineCohereTranscribeModelConfig,
}
#[repr(C)]
struct SherpaOnnxOfflineLMConfig {
    model: *const c_char,
    scale: f32,
}
#[repr(C)]
struct SherpaOnnxHomophoneReplacerConfig {
    dict_dir: *const c_char,
    lexicon: *const c_char,
    rule_fsts: *const c_char,
}
#[repr(C)]
struct SherpaOnnxOfflineRecognizerConfig {
    feat_config: SherpaOnnxFeatureConfig,
    model_config: SherpaOnnxOfflineModelConfig,
    lm_config: SherpaOnnxOfflineLMConfig,
    decoding_method: *const c_char,
    max_active_paths: i32,
    hotwords_file: *const c_char,
    hotwords_score: f32,
    rule_fsts: *const c_char,
    rule_fars: *const c_char,
    blank_penalty: f32,
    hr: SherpaOnnxHomophoneReplacerConfig,
}

type Handle = *const c_void;
type Create = unsafe extern "C" fn(*const SherpaOnnxOfflineRecognizerConfig) -> Handle;
type Stream = unsafe extern "C" fn(Handle) -> Handle;
type Destroy = unsafe extern "C" fn(Handle);
type Decode = unsafe extern "C" fn(Handle, Handle);
type Accept = unsafe extern "C" fn(Handle, i32, *const f32, i32);
type Get = unsafe extern "C" fn(Handle) -> *const Recognition;
type Free = unsafe extern "C" fn(*const Recognition);
#[repr(C)]
struct Recognition {
    text: *const c_char,
}

pub struct Whisper {
    _library: Library,
    engine: Handle,
    create_stream: Stream,
    destroy_stream: Destroy,
    destroy_engine: Destroy,
    decode: Decode,
    accept: Accept,
    get: Get,
    free: Free,
}
impl Whisper {
    pub fn new(voice: &Path) -> Result<Self> {
        let root = voice.join("English");
        let files = [
            "base.en-encoder.int8.onnx",
            "base.en-decoder.int8.onnx",
            "base.en-tokens.txt",
        ]
        .map(|name| root.join(name));
        if !files.iter().all(|file| file.is_file()) {
            return Err("Offline English model missing".into());
        }
        let [encoder, decoder, tokens] =
            files.map(|file| CString::new(file.to_string_lossy().as_bytes()));
        let (encoder, decoder, tokens) = (encoder?, decoder?, tokens?);
        let mut cfg: SherpaOnnxOfflineRecognizerConfig = unsafe { std::mem::zeroed() };
        cfg.feat_config.sample_rate = 16000;
        cfg.feat_config.feature_dim = 80;
        cfg.model_config.whisper.encoder = encoder.as_ptr();
        cfg.model_config.whisper.decoder = decoder.as_ptr();
        cfg.model_config.whisper.language = c"en".as_ptr();
        cfg.model_config.whisper.task = c"transcribe".as_ptr();
        cfg.model_config.whisper.tail_paddings = 100;
        cfg.model_config.tokens = tokens.as_ptr();
        cfg.model_config.num_threads = 4;
        cfg.model_config.provider = c"cpu".as_ptr();
        cfg.model_config.model_type = c"whisper".as_ptr();
        cfg.decoding_method = c"greedy_search".as_ptr();
        unsafe {
            let library = Library::load_with_flags(
                voice.join("sherpa-onnx-c-api.dll"),
                LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_DEFAULT_DIRS,
            )?;
            let create = *library.get::<Create>(b"SherpaOnnxCreateOfflineRecognizer")?;
            let create_stream = *library.get::<Stream>(b"SherpaOnnxCreateOfflineStream")?;
            let destroy_stream = *library.get::<Destroy>(b"SherpaOnnxDestroyOfflineStream")?;
            let destroy_engine = *library.get::<Destroy>(b"SherpaOnnxDestroyOfflineRecognizer")?;
            let accept = *library.get::<Accept>(b"SherpaOnnxAcceptWaveformOffline")?;
            let decode = *library.get::<Decode>(b"SherpaOnnxDecodeOfflineStream")?;
            let get = *library.get::<Get>(b"SherpaOnnxGetOfflineStreamResult")?;
            let free = *library.get::<Free>(b"SherpaOnnxDestroyOfflineRecognizerResult")?;
            let engine = create(&cfg);
            if engine.is_null() {
                return Err("Whisper initialization failed".into());
            }
            Ok(Self {
                _library: library,
                engine,
                create_stream,
                destroy_stream,
                destroy_engine,
                accept,
                decode,
                get,
                free,
            })
        }
    }
    pub fn transcribe(&self, pcm: &[i16]) -> Result<String> {
        let samples: Vec<_> = pcm.iter().map(|&s| f32::from(s) / 32768.).collect();
        unsafe {
            let stream = (self.create_stream)(self.engine);
            if stream.is_null() {
                return Err("Whisper stream initialization failed".into());
            }
            (self.accept)(stream, 16000, samples.as_ptr(), samples.len() as i32);
            (self.decode)(self.engine, stream);
            let result = (self.get)(stream);
            let text = result.as_ref().and_then(|value| {
                (!value.text.is_null()).then(|| {
                    CStr::from_ptr(value.text)
                        .to_string_lossy()
                        .trim()
                        .to_owned()
                })
            });
            if !result.is_null() {
                (self.free)(result)
            }
            (self.destroy_stream)(stream);
            text.ok_or_else(|| "Whisper transcription unavailable".into())
        }
    }
}
impl Drop for Whisper {
    fn drop(&mut self) {
        unsafe { (self.destroy_engine)(self.engine) }
    }
}

#[test]
#[ignore = "uses the optional offline English model"]
fn transcribes_wake_command() {
    let root = std::env::var_os("TEST_VOICE").unwrap();
    let whisper = Whisper::new(Path::new(&root)).unwrap();
    let _com = crate::speech::Apartment::init().unwrap();
    let pcm = crate::speech::Voice::new()
        .unwrap()
        .synthesize("Hey Jarvis, what time is it?")
        .unwrap();
    let started = std::time::Instant::now();
    let text = whisper.transcribe(&pcm).unwrap();
    println!("{text} ({:.2}s)", started.elapsed().as_secs_f32());
    assert!(text.to_lowercase().contains("what time is it"));
}
