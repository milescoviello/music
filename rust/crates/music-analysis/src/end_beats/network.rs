use std::path::Path;
use std::sync::Arc;

use tract_onnx::prelude::*;

use super::spectrogram::BANDS;

pub const FRAMES: usize = 1500;

pub struct Network {
    plan: Arc<TypedRunnableModel>,
}

pub struct Logits {
    pub beats: Vec<f32>,
    pub downbeats: Vec<f32>,
}

impl Network {
    pub fn load(path: &Path) -> Result<Network, String> {
        let failed = |e: TractError| format!("the beat model at {} did not load: {e}", path.display());
        let mut model = tract_onnx::onnx()
            .model_for_path(path)
            .and_then(|m| m.with_input_fact(0, f32::fact([1, FRAMES, BANDS]).into()))
            .map_err(failed)?;
        model.select_outputs_by_name(["beat", "downbeat"]).map_err(failed)?;
        let plan = model.into_optimized().and_then(|m| m.into_runnable()).map_err(failed)?;
        Ok(Network { plan })
    }

    pub fn run(&self, spectrogram: Vec<f32>) -> Result<Logits, String> {
        let input = tract_ndarray::Array3::from_shape_vec((1, FRAMES, BANDS), spectrogram)
            .map_err(|e| e.to_string())?
            .into_tensor();
        let outputs = self.plan.run(tvec!(input.into())).map_err(|e| e.to_string())?;
        let values = |i: usize| -> Result<Vec<f32>, String> {
            let output = outputs[i].to_plain_array_view::<f32>().map_err(|e| e.to_string())?;
            Ok(output.iter().copied().collect())
        };
        Ok(Logits {
            beats: values(0)?,
            downbeats: values(1)?,
        })
    }
}
