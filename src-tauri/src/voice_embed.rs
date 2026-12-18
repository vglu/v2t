//! Card 158 (ADR 0013): the voice vector of each phrase, made here and kept only in memory.
//!
//! The sound of a phrase becomes kaldi-style filter-bank features (the ones WeSpeaker was trained
//! on), and the `embedding.onnx` that the `speakers` component already ships turns them into one
//! vector. onnxruntime is the one of that component, loaded by path: there is no second runtime.
//! A vector is only ever the return value of `embed`: it is not stored and not written down.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

use async_trait::async_trait;
use kaldi_native_fbank::fbank::{FbankComputer, FbankOptions};
use kaldi_native_fbank::online::{FeatureComputer, OnlineFeature};
use tokio_util::sync::CancellationToken;

use crate::speaker_split::Span;
use crate::speakers::SeparationError;

const RATE: usize = 16_000;
/// Filter banks in a frame: the input width of the model.
const BINS: usize = 80;

/// The mean-normalised filter banks of the sound: `(frames, features)` with the frames one after
/// the other. `None` when there is no frame (an empty sound).
///
/// The settings are what sherpa-onnx uses for this model (its metadata says `normalize_samples=0`
/// and `feature_normalize_type=global-mean`): the samples keep their 16-bit scale, povey window,
/// pre-emphasis 0.97, DC offset removed, no dither, no frame energy, 80 banks from 20 Hz to
/// 7600 Hz, frames centred on their time (`snip_edges` OFF, the edges are mirrored), and the mean
/// of each bank over the whole sound is taken off. The golden test compares the result with
/// sherpa-onnx itself; with `snip_edges` on, the cosine to it was 0.97 only.
pub(crate) fn fbank(samples: &[i16]) -> Option<(usize, Vec<f32>)> {
    let mut opts = FbankOptions::default();
    opts.use_energy = false;
    // The crate floors the energy at 1e-20, kaldi at the machine epsilon (1.2e-7): the log is
    // taken here, or a frame of digital silence would be 30 nepers off.
    opts.use_log_fbank = false;
    opts.frame_opts.samp_freq = RATE as f32;
    opts.frame_opts.dither = 0.0;
    opts.frame_opts.snip_edges = false;
    opts.mel_opts.num_bins = BINS;
    opts.mel_opts.low_freq = 20.0;
    // A negative top edge is counted from the Nyquist frequency: 8000 - 400 = 7600 Hz.
    opts.mel_opts.high_freq = -400.0;
    let computer = FeatureComputer::Fbank(FbankComputer::new(opts).ok()?);
    let mut online = OnlineFeature::new(computer);
    let wave: Vec<f32> = samples.iter().map(|&s| f32::from(s)).collect();
    online.accept_waveform(RATE as f32, &wave);
    online.input_finished();
    let frames = online.num_frames_ready();
    if frames == 0 {
        return None;
    }
    let mut out = Vec::with_capacity(frames * BINS);
    for i in 0..frames {
        out.extend(online.get_frame(i)?.iter().map(|e| e.max(f32::EPSILON).ln()));
    }
    let mut mean = vec![0.0f64; BINS];
    for row in out.chunks_exact(BINS) {
        mean.iter_mut().zip(row).for_each(|(m, v)| *m += f64::from(*v));
    }
    mean.iter_mut().for_each(|m| *m /= frames as f64);
    for row in out.chunks_exact_mut(BINS) {
        row.iter_mut().zip(&mean).for_each(|(v, m)| *v -= *m as f32);
    }
    out.iter().all(|v| v.is_finite()).then_some((frames, out))
}

/// The vector with length 1; `None` for a vector of zero length or with a number that is not one.
pub(crate) fn unit_length(mut vector: Vec<f32>) -> Option<Vec<f32>> {
    let norm = vector.iter().map(|v| f64::from(*v).powi(2)).sum::<f64>().sqrt();
    if !norm.is_finite() || norm <= 0.0 {
        return None;
    }
    vector.iter_mut().for_each(|v| *v = (f64::from(*v) / norm) as f32);
    Some(vector)
}

/// Gives the voice vector of each phrase of a sound. The seam of ADR 0013: the pipeline
/// of the split talks to this, a test talks to a stand-in.
#[async_trait]
pub(crate) trait EmbeddingExtractor: Send + Sync {
    /// One vector of length 1 for each span, in the order of the spans; `None` for a span that
    /// cannot be told (no sound there). `progress` is the share of the spans done, 0..=100.
    async fn embed(
        &self,
        samples: Arc<Vec<i16>>,
        spans: &[Span],
        cancel: &CancellationToken,
        progress: &(dyn Fn(f32) + Send + Sync),
    ) -> Result<Vec<Option<Vec<f32>>>, SeparationError>;
}

/// The model of the `speakers` component run by the onnxruntime of the same component.
pub(crate) struct OrtEmbedder {
    session: Arc<Mutex<ort::session::Session>>,
}

/// The runtime and the model of the installed component.
pub(crate) struct EmbeddingFiles {
    pub runtime: PathBuf,
    pub model: PathBuf,
}

impl EmbeddingFiles {
    /// `None` until the component is installed whole.
    pub(crate) fn installed() -> Option<Self> {
        let (dir, entry) = crate::components::installed_dir(crate::speakers_local::COMPONENT)?;
        let runtime = entry.files.iter().find(|f| {
            let name = f.rsplit('/').next().unwrap_or(f);
            name == "onnxruntime.dll" || name == "libonnxruntime.dylib" || name == "libonnxruntime.so"
        })?;
        let model = entry.parts.get(1)?.files.iter().find(|f| f.ends_with(".onnx"))?;
        Some(EmbeddingFiles { runtime: dir.join(runtime), model: dir.join(model) })
    }
}

fn failed(what: &str, e: impl std::fmt::Display) -> SeparationError {
    SeparationError::Failed(format!("voice vectors: {what}: {e}"))
}

/// The one environment of the process. The first load decides which runtime it is; the
/// telemetry of onnxruntime (on by default) is switched off: nothing leaves the computer.
fn environment(runtime: &Path) -> Result<ort::environment::Environment, SeparationError> {
    static ENVIRONMENT: OnceLock<ort::environment::Environment> = OnceLock::new();
    if let Some(environment) = ENVIRONMENT.get() {
        return Ok(environment.clone());
    }
    let built = ort::init_from(runtime)
        .map_err(|e| failed("runtime", e))?
        .with_telemetry(false)
        .build()
        .map_err(|e| failed("runtime", e))?;
    Ok(ENVIRONMENT.get_or_init(|| built).clone())
}

impl OrtEmbedder {
    /// Loads the runtime from `runtime` (the first load of the process decides which one it is)
    /// and the model from `model`. Blocking: call from a blocking thread.
    pub(crate) fn load(runtime: &Path, model: &Path, threads: usize) -> Result<Self, SeparationError> {
        let environment = environment(runtime)?;
        let session = ort::session::Session::builder(&environment)
            .map_err(|e| failed("model", e))?
            .with_intra_threads(threads.max(1))
            .map_err(|e| failed("model", e))?
            .commit_from_file(model)
            .map_err(|e| failed("model", e))?;
        Ok(OrtEmbedder { session: Arc::new(Mutex::new(session)) })
    }

    /// The vector of one sound; `None` when it is shorter than one window.
    fn one(session: &Mutex<ort::session::Session>, samples: &[i16]) -> Result<Option<Vec<f32>>, SeparationError> {
        let Some((frames, features)) = fbank(samples) else { return Ok(None) };
        let input = ort::value::Tensor::from_array(([1usize, frames, BINS], features)).map_err(|e| failed("input", e))?;
        let mut session = session.lock().map_err(|_| failed("model", "poisoned"))?;
        let outputs = session.run(ort::inputs!["feats" => input]).map_err(|e| failed("run", e))?;
        let (_, data) = outputs[0].try_extract_tensor::<f32>().map_err(|e| failed("output", e))?;
        Ok(unit_length(data.to_vec()))
    }

    /// The vector of a whole sound, without cutting spans (the golden test uses this).
    #[cfg(test)]
    pub(crate) fn embed_sound(&self, samples: &[i16]) -> Result<Option<Vec<f32>>, SeparationError> {
        Self::one(&self.session, samples)
    }
}

#[async_trait]
impl EmbeddingExtractor for OrtEmbedder {
    async fn embed(
        &self,
        samples: Arc<Vec<i16>>,
        spans: &[Span],
        cancel: &CancellationToken,
        progress: &(dyn Fn(f32) + Send + Sync),
    ) -> Result<Vec<Option<Vec<f32>>>, SeparationError> {
        let per_ms = RATE / 1_000;
        let mut vectors = Vec::with_capacity(spans.len());
        for (done, span) in spans.iter().enumerate() {
            if cancel.is_cancelled() {
                return Err(SeparationError::Cancelled);
            }
            let (session, samples) = (self.session.clone(), samples.clone());
            let (from, to) = (span.start_ms as usize * per_ms, span.end_ms as usize * per_ms);
            // Heavy work off the async threads, one phrase at a time so that a stop is heard.
            let vector = tokio::task::spawn_blocking(move || {
                let to = to.min(samples.len());
                if to <= from {
                    return Ok(None);
                }
                Self::one(&session, &samples[from..to])
            })
            .await
            .map_err(|e| failed("thread", e))??;
            vectors.push(vector);
            progress((done + 1) as f32 * 100.0 / spans.len() as f32);
        }
        Ok(vectors)
    }
}

#[cfg(test)]
#[path = "voice_embed_tests.rs"]
mod tests;
