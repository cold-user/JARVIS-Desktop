//! SAPI in-process recognizer and local Windows text-to-speech. PCM stays in memory.
use std::time::{Duration, Instant};
use windows::{
    Win32::{
        Media::{Audio::WAVEFORMATEX, Speech::*},
        System::Com::*,
    },
    core::{GUID, HSTRING, IUnknown, Interface, PCWSTR, PWSTR, w},
};
pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
const PCM: GUID = GUID::from_u128(0xc31adbae_527f_4ff5_a230_f62bb61ff70c);
pub fn format() -> WAVEFORMATEX {
    WAVEFORMATEX {
        wFormatTag: 1,
        nChannels: 1,
        nSamplesPerSec: 16000,
        nAvgBytesPerSec: 32000,
        nBlockAlign: 2,
        wBitsPerSample: 16,
        cbSize: 0,
    }
}
pub struct Apartment;
impl Apartment {
    pub fn init() -> Result<Self> {
        unsafe {
            CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
        }
        Ok(Self)
    }
}
impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe { CoUninitialize() }
    }
}
fn memory() -> Result<(IStream, ISpStream)> {
    unsafe {
        let mem = StructuredStorage::CreateStreamOnHGlobal(Default::default(), true)?;
        let stream: ISpStream = CoCreateInstance(&SpStream, None, CLSCTX_INPROC_SERVER)?;
        stream.SetBaseStream(&mem, &PCM, &format())?;
        Ok((mem, stream))
    }
}
pub struct Voice(ISpVoice);
impl Voice {
    pub fn new() -> Result<Self> {
        Ok(Self(unsafe {
            CoCreateInstance(&SpVoice, None, CLSCTX_INPROC_SERVER)?
        }))
    }
    pub fn say(&self, text: &str) -> Result<()> {
        let msg = HSTRING::from(text.replace('\0', " "));
        unsafe { self.0.Speak(&msg, 17, None)? }
        Ok(())
    }
    pub fn stop(&self) {
        unsafe {
            let _ = self.0.Speak(w!(""), 3, None);
        }
    }
    pub fn playing(&self) -> bool {
        unsafe {
            let mut status = SPVOICESTATUS::default();
            self.0.GetStatus(&mut status, std::ptr::null_mut()).is_ok()
                && status.dwRunningState != SPRS_DONE.0 as u32
        }
    }
    pub fn synthesize(&self, text: &str) -> Result<Vec<i16>> {
        let (mem, stream) = memory()?;
        unsafe {
            self.0.SetOutput(&stream, false)?;
            self.0.Speak(&HSTRING::from(text), 16, None)?;
            let mut size = 0;
            mem.Seek(0, STREAM_SEEK_END, Some(&mut size))?;
            if !(2..=2_000_000).contains(&size) {
                return Err("Speech output empty".into());
            }
            mem.Seek(0, STREAM_SEEK_SET, None)?;
            let mut data = vec![0i16; size as usize / 2];
            mem.Read(data.as_mut_ptr().cast(), (data.len() * 2) as u32, None)
                .ok()?;
            Ok(data)
        }
    }
}
pub struct Decoder {
    rec: ISpRecognizer,
    ctx: ISpRecoContext,
    dictation: ISpRecoGrammar,
    commands: ISpRecoGrammar,
}
impl Decoder {
    pub fn new() -> Result<Self> {
        unsafe {
            let rec: ISpRecognizer =
                CoCreateInstance(&SpInprocRecognizer, None, CLSCTX_INPROC_SERVER)?;
            let ctx = rec.CreateRecoContext()?;
            ctx.SetNotifyWin32Event()?;
            let bits = (1u64 << 38) | (1u64 << 34) | (1u64 << 30) | (1u64 << 33);
            ctx.SetInterest(bits, bits)?;
            let dictation = ctx.CreateGrammar(1)?;
            dictation.LoadDictation(PCWSTR::null(), SPLO_STATIC)?;
            let commands = ctx.CreateGrammar(2)?;
            let mut state = SPSTATEHANDLE::default();
            commands.GetRule(w!("JarvisCommands"), 2, 33, true, &mut state)?;
            for wake in [
                "Jarvis",
                "hey Jarvis",
                "hello Jarvis",
                "hi Jarvis",
                "yo Jarvis",
            ] {
                for cmd in [
                    "",
                    "what time is it",
                    "what is the date",
                    "what is eight plus six",
                    "open calculator",
                    "open notepad",
                    "remember my face",
                    "open the camera",
                    "show camera",
                    "turn off the camera",
                    "show chat",
                    "hide chat",
                    "hide panels",
                    "show activity",
                    "mouse mode",
                    "mouse mode on",
                    "hand mouse",
                    "track my hand",
                    "stop mouse mode",
                    "reset the reactor",
                    "cancel timer",
                    "how much time is left",
                    "set a timer for five minutes",
                    "help",
                ] {
                    let phrase = HSTRING::from(format!("{wake} {cmd}").trim());
                    commands.AddWordTransition(
                        state,
                        SPSTATEHANDLE::default(),
                        &phrase,
                        w!(" "),
                        SPWT_LEXICAL,
                        1.,
                        std::ptr::null(),
                    )?;
                }
            }
            commands.Commit(0)?;
            Ok(Self {
                rec,
                ctx,
                dictation,
                commands,
            })
        }
    }
    fn drain(&self) -> Result<(String, bool)> {
        let mut words = vec![];
        let mut done = false;
        unsafe {
            loop {
                let mut event = SPEVENT::default();
                let mut n = 0;
                self.ctx.GetEvents(1, &mut event, &mut n)?;
                if n == 0 {
                    break;
                }
                match event._bitfield & 65535 {
                    34 => done = true,
                    38 if event.lParam.0 != 0 => {
                        let object = IUnknown::from_raw(event.lParam.0 as *mut _);
                        let result: ISpRecoResult = object.cast()?;
                        let mut buf = PWSTR::null();
                        result.GetText(0, u32::MAX, true, &mut buf, None)?;
                        if !buf.is_null() {
                            let text = buf.to_string();
                            CoTaskMemFree(Some(buf.0.cast()));
                            if let Ok(word) = text {
                                words.push(word)
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
        Ok((words.join(" "), done))
    }
    pub fn decode(&self, samples: &[i16], dictate: bool) -> Result<String> {
        let (mem, stream) = memory()?;
        unsafe {
            self.rec.SetRecoState(SPRST_INACTIVE_WITH_PURGE)?;
            let _ = self.drain()?;
            mem.Write(
                samples.as_ptr().cast(),
                std::mem::size_of_val(samples) as u32,
                None,
            )
            .ok()?;
            let silence = [0u8; 19200];
            mem.Write(silence.as_ptr().cast(), silence.len() as u32, None)
                .ok()?;
            mem.Seek(0, STREAM_SEEK_SET, None)?;
            self.rec.SetInput(&stream, true)?;
            self.commands
                .SetRuleIdState(2, if dictate { SPRS_INACTIVE } else { SPRS_ACTIVE })?;
            self.dictation.SetDictationState(SPRS_ACTIVE)?;
            self.rec.SetRecoState(SPRST_ACTIVE)?;
        }
        let deadline = Instant::now() + Duration::from_secs(8);
        let mut out = vec![];
        while Instant::now() < deadline {
            let (words, end) = self.drain()?;
            if !words.is_empty() {
                out.push(words)
            }
            if end {
                return Ok(out.join(" "));
            }
            std::thread::sleep(Duration::from_millis(8));
        }
        Err("Speech recognition timeout".into())
    }
}
pub fn probe() -> Result<String> {
    let _com = Apartment::init()?;
    let decoder = Decoder::new()?;
    let mut heard = vec![];
    for text in ["Hey Jarvis what time is it", "Jarvis track my hand"] {
        let voice = Voice::new()?;
        let samples = voice.synthesize(text)?;
        let result = decoder.decode(&samples, false)?;
        heard.push(result);
    }
    Ok(heard.join(" / "))
}
#[test]
#[ignore]
fn voice_test() {
    let result = probe().unwrap();
    println!("Recognized {result}");
    assert!(
        result.to_lowercase().contains("what time is it")
            && result.to_lowercase().contains("track my hand")
    );
}
