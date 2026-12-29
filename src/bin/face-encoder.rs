use std::{
    io::{Read, Write},
    path::Path,
};
use windows::{
    AI::MachineLearning::*,
    Win32::System::WinRT::*,
    core::{HSTRING, Interface},
};
type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
pub struct Encoder {
    session: LearningModelSession,
    input: HSTRING,
    output: HSTRING,
}
impl Encoder {
    pub fn new(folder: &Path) -> Result<Self> {
        let path = folder.join("models/face_recognition_sface_2021dec.onnx");
        let model = LearningModel::LoadFromFilePath(&HSTRING::from(path.as_os_str()))?;
        Ok(Self {
            input: model.InputFeatures()?.GetAt(0)?.Name()?,
            output: model.OutputFeatures()?.GetAt(0)?.Name()?,
            session: LearningModelSession::CreateFromModel(&model)?,
        })
    }
    fn encode(&self, rgb: &[u8]) -> Result<Vec<f32>> {
        if rgb.len() != 112 * 112 * 3 {
            return Err("Invalid face dimensions".into());
        }
        let mut pixels = vec![0.; rgb.len()];
        for (i, p) in rgb.chunks_exact(3).enumerate() {
            for k in 0..3 {
                pixels[i + k * 112 * 112] = p[k] as f32;
            }
        }
        let input = TensorFloat::CreateFromShapeArrayAndDataArray(&[1, 3, 112, 112], &pixels)?;
        let binding = LearningModelBinding::CreateFromSession(&self.session)?;
        binding.Bind(&self.input, &input)?;
        let result = self.session.Evaluate(&binding, &HSTRING::new())?;
        let vec = result
            .Outputs()?
            .Lookup(&self.output)?
            .cast::<TensorFloat>()?
            .GetAsVectorView()?;
        let mut values = [0f32; 128];
        if vec.Size()? != 128 || vec.GetMany(0, &mut values)? != 128 {
            return Err("Bad embedding".into());
        }
        let length = values.iter().map(|x| x * x).sum::<f32>().sqrt();
        if !length.is_finite() || length < 0.0001 {
            return Err("Invalid embedding".into());
        }
        Ok(values.iter().map(|v| v / length).collect())
    }
}

fn main() -> Result<()> {
    unsafe {
        RoInitialize(RO_INIT_MULTITHREADED)?;
    }
    let model = Encoder::new(std::env::current_exe()?.parent().unwrap())?;
    let mut input = std::io::stdin().lock();
    let mut output = std::io::stdout().lock();
    let mut rgb = vec![0; 112 * 112 * 3];
    while input.read_exact(&mut rgb).is_ok() {
        for x in model.encode(&rgb)? {
            output.write_all(&x.to_le_bytes())?;
        }
        output.flush()?;
    }
    Ok(())
}
