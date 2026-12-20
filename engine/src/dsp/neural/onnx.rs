//! DPDFNet as an ONNX file, run by `tract` (a pure-Rust runtime).
//!
//! The file holds the network and, in its metadata, what a stream starts with: a state vector
//! of 45,424 numbers that the network gives back after each frame and wants again with the next,
//! of which the first 128 are set from the metadata and the rest are zero. Nothing about the
//! model is hard-coded here but the names of those entries, and the numbers the frame loop has
//! fixed (16 kHz, 320-sample windows, 160 per hop, 161 bins) are checked against the file.

use std::fmt::{self, Debug};
use std::path::{Path, PathBuf};

use num_complex::Complex32;
use tract_onnx::prelude::*;

use super::frames::{BINS, FRAME_LEN, FrameModel, HOP, MODEL_RATE_HZ, ModelError};

/// The file the model is kept in, inside the models folder.
pub const MODEL_FILE: &str = "dpdfnet2.onnx";
/// Where the file can be fetched, for the message that says so.
pub const MODEL_URL: &str =
    "https://huggingface.co/Ceva-IP/DPDFNet/resolve/main/onnx/dpdfnet2.onnx";

/// Samples at [`MODEL_RATE_HZ`] by which the model's answer trails the frame it was given: it
/// is about 40 ms behind. Measured against the Python reference (`out0` against the clean
/// speech, 640 samples) and checked by `engine/tests/neural_model.rs`.
const DELAY: usize = 640;

/// Why the model file could not be used.
#[derive(Debug, thiserror::Error)]
pub enum LoadError {
    #[error("the model file {path} is missing; it can be downloaded from {url}")]
    Missing { path: PathBuf, url: &'static str },
    #[error("the model file {path} could not be read: {reason}")]
    Unreadable { path: PathBuf, reason: String },
    #[error("the model file {path} is not what this version expects: {reason}")]
    Unexpected { path: PathBuf, reason: String },
}

type Runnable = TypedRunnableModel;

/// A loaded DPDFNet, with its state.
pub struct OnnxModel {
    model: Arc<Runnable>,
    /// The state the next frame starts from.
    state: Vec<f32>,
    /// The state a stream starts from, from the file's metadata.
    start: Vec<f32>,
    /// The spectrum as the model takes it: real and imaginary parts alternating.
    input: Vec<f32>,
}

impl OnnxModel {
    /// Load the model from `folder`.
    ///
    /// # Errors
    ///
    /// Returns why the file is missing, unreadable, or not the model this code was written for.
    pub fn load(folder: &Path) -> Result<Self, LoadError> {
        let path = folder.join(MODEL_FILE);
        if !path.is_file() {
            return Err(LoadError::Missing {
                path,
                url: MODEL_URL,
            });
        }
        let unreadable = |error: TractError| LoadError::Unreadable {
            path: path.clone(),
            reason: error.to_string(),
        };
        let proto = onnx().proto_model_for_path(&path).map_err(unreadable)?;
        let unexpected = |reason: String| LoadError::Unexpected {
            path: path.clone(),
            reason,
        };
        let meta = |key: &str| -> Result<&str, LoadError> {
            proto
                .metadata_props
                .iter()
                .find(|entry| entry.key == key)
                .map(|entry| entry.value.as_str())
                .ok_or_else(|| unexpected(format!("it has no `{key}` entry")))
        };
        for (key, wanted) in [
            ("sample_rate", MODEL_RATE_HZ.to_string()),
            ("n_fft", FRAME_LEN.to_string()),
            ("hop_length", HOP.to_string()),
            ("freq_bins", BINS.to_string()),
            ("window_type", "vorbis".to_owned()),
        ] {
            let found = meta(key)?;
            if found != wanted {
                return Err(unexpected(format!("`{key}` is {found}, not {wanted}")));
            }
        }
        let number = |key: &str| -> Result<usize, LoadError> {
            meta(key)?
                .parse()
                .map_err(|_| unexpected(format!("`{key}` is not a number")))
        };
        let list = |key: &str, length: usize| -> Result<Vec<f32>, LoadError> {
            let values: Result<Vec<f32>, _> =
                meta(key)?.split(',').map(|v| v.trim().parse()).collect();
            values
                .ok()
                .filter(|values| values.len() == length)
                .ok_or_else(|| unexpected(format!("`{key}` is not {length} numbers")))
        };
        let state_size = number("state_size")?;
        let erb = number("erb_norm_state_size")?;
        let spec = number("spec_norm_state_size")?;
        if erb + spec > state_size {
            return Err(unexpected(
                "its state is smaller than its normalisers".to_owned(),
            ));
        }
        let mut state = vec![0.0_f32; state_size];
        state[..erb].copy_from_slice(&list("erb_norm_init", erb)?);
        state[erb..erb + spec].copy_from_slice(&list("spec_norm_init", spec)?);

        let model = onnx()
            .model_for_proto_model(&proto)
            .and_then(|model| model.into_optimized())
            .and_then(|model| model.into_runnable())
            .map_err(unreadable)?;
        let mut loaded = Self {
            model,
            start: state.clone(),
            state,
            input: vec![0.0; BINS * 2],
        };
        // One frame of silence, to find a model that loads but does not run, or whose answer
        // is the wrong shape, here and not in the middle of a stream; then start again.
        let silence = vec![Complex32::default(); BINS];
        let mut answer = vec![Complex32::default(); BINS];
        loaded
            .run(&silence, &mut answer)
            .map_err(|error| unexpected(error.to_string()))?;
        loaded.reset();
        Ok(loaded)
    }
}

impl OnnxModel {
    /// The sum of the state's sizes: for a test to see that it is being carried.
    pub fn state_sum(&self) -> f64 {
        self.state.iter().map(|v| f64::from(v.abs())).sum()
    }
}

impl FrameModel for OnnxModel {
    fn run(
        &mut self,
        spectrum: &[Complex32],
        enhanced: &mut [Complex32],
    ) -> Result<(), ModelError> {
        for (k, bin) in spectrum.iter().enumerate() {
            self.input[2 * k] = bin.re;
            self.input[2 * k + 1] = bin.im;
        }
        let failed = |error: TractError| ModelError(error.to_string());
        let spec = tract_ndarray::Array4::from_shape_vec((1, 1, BINS, 2), self.input.clone())
            .map_err(|error| ModelError(error.to_string()))?;
        let state = tract_ndarray::Array1::from_vec(std::mem::take(&mut self.state));
        let result = self
            .model
            .run(tvec!(
                Tensor::from(spec).into_tvalue(),
                Tensor::from(state).into_tvalue()
            ))
            .map_err(failed)?;
        let answer = result[0].to_plain_array_view::<f32>().map_err(failed)?;
        let next = result[1].to_plain_array_view::<f32>().map_err(failed)?;
        if answer.len() != BINS * 2 {
            return Err(ModelError(format!(
                "it answered with {} numbers",
                answer.len()
            )));
        }
        let mut values = answer.iter().copied();
        for bin in enhanced.iter_mut() {
            *bin = Complex32::new(
                values.next().unwrap_or_default(),
                values.next().unwrap_or_default(),
            );
        }
        self.state = next.iter().copied().collect();
        Ok(())
    }

    fn delay(&self) -> usize {
        DELAY
    }

    fn reset(&mut self) {
        self.state.clone_from(&self.start);
    }
}

impl Debug for OnnxModel {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OnnxModel")
            .field("state_size", &self.state.len())
            .finish_non_exhaustive()
    }
}
