//! The network itself, through tract.

use std::path::Path;
use std::sync::Arc;

use tract_onnx::prelude::*;

use super::{BANDS, OUTPUTS, PATCH};

/// The loaded network, shared by every analysis on the machine.
pub struct Model {
    plan: Arc<TypedRunnableModel>,
}

impl Model {
    /// Loads Essentia's ONNX export (`msd-musicnn-1.onnx`).
    pub fn load(path: &Path) -> Result<Model, String> {
        let failed = |e: TractError| format!("the model at {} did not load: {e}", path.display());
        let mut model = tract_onnx::onnx()
            .model_for_path(path)
            .and_then(|m| m.with_input_fact(0, f32::fact([1, PATCH, BANDS]).into()))
            .map_err(failed)?;
        model.select_outputs_by_name(["model/Sigmoid"]).map_err(failed)?;
        let plan = model.into_optimized().and_then(|m| m.into_runnable()).map_err(failed)?;
        Ok(Model { plan })
    }

    /// The 50 outputs for one patch of 187 frames of 96 bands.
    pub fn predict(&self, patch: &[[f32; BANDS]]) -> Result<[f32; OUTPUTS], String> {
        let flat: Vec<f32> = patch.iter().flat_map(|f| f.iter().copied()).collect();
        let input = tract_ndarray::Array3::from_shape_vec((1, PATCH, BANDS), flat)
            .map_err(|e| e.to_string())?
            .into_tensor();
        let outputs = self.plan.run(tvec!(input.into())).map_err(|e| e.to_string())?;
        let values = outputs[0].to_plain_array_view::<f32>().map_err(|e| e.to_string())?;
        if values.len() < OUTPUTS {
            return Err(format!("the model gave {} outputs, not {OUTPUTS}", values.len()));
        }
        let mut out = [0.0f32; OUTPUTS];
        for (o, v) in out.iter_mut().zip(values.iter()) {
            *o = *v;
        }
        Ok(out)
    }
}
