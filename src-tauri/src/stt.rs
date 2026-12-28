//! Speech-to-text with the Parakeet Ultra model via sherpa-onnx (ADR 0002, 0015).

use std::borrow::Cow;
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};
use sherpa_onnx::{OfflineRecognizer, OfflineRecognizerConfig, OfflineTransducerModelConfig};

use crate::dictionary::Entry;

/// Pinned INT8 export of Parakeet Ultra on Hugging Face.
const MODEL_URL: &str = "https://huggingface.co/csukuangfj/sherpa-onnx-nemo-parakeet-tdt-0.6b-ultra-int8/resolve/4b0343cafa24552cee726dedd0c36d7aaf97d87d";
const MODEL_DIR: &str = "parakeet-tdt-0.6b-ultra-int8";
const ENCODER: &str = "encoder.int8.onnx";
const DECODER: &str = "decoder.int8.onnx";
const JOINER: &str = "joiner.int8.onnx";
const TOKENS: &str = "tokens.txt";
const BPE_VOCAB: &str = "bpe.vocab";

struct ModelFile {
    name: &'static str,
    bytes: u64,
    sha256: &'static str,
}

const MODEL_FILES: [ModelFile; 5] = [
    ModelFile {
        name: BPE_VOCAB,
        bytes: 117_408,
        sha256: "41d5e71b3591642eff088151efd7acd4e750124cc0054c8ba9fa3245187a4804",
    },
    ModelFile {
        name: TOKENS,
        bytes: 93_939,
        sha256: "d58544679ea4bc6ac563d1f545eb7d474bd6cfa467f0a6e2c1dc1c7d37e3c35d",
    },
    ModelFile {
        name: JOINER,
        bytes: 6_355_277,
        sha256: "8a71aaccfdba3d451775507a889afd2257d2e754463fd81095a8c8f290f924c2",
    },
    ModelFile {
        name: DECODER,
        bytes: 11_845_274,
        sha256: "1fab98fe6c12aded87d2da66272cc9e148d0a0044ce3850a12fe56302ec4a922",
    },
    ModelFile {
        name: ENCODER,
        bytes: 653_312_951,
        sha256: "11c856ea0e80397aeff33bdb14ff80e7adf67d331da1797626a9c57b16aa1250",
    },
];

/// More threads made recognition slower, not faster, on an 8-thread CPU
/// (ADR 0015), and the rest of the machine stays responsive.
const MAX_THREADS: usize = 4;

/// Recordings with a lower peak are amplified to `TARGET_PEAK`: the model
/// makes more mistakes on very quiet input (k2-fsa/sherpa-onnx#4024).
const QUIET_PEAK: f32 = 0.25;
const TARGET_PEAK: f32 = 0.5;
/// Limit, so that a recording of an almost silent room stays quiet.
const MAX_GAIN: f32 = 50.0;

/// Beam search costs about three times the decoding time of greedy search
/// on CPU but is required for hotwords (ADR 0011).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Decoding {
    pub beam_search: bool,
    /// Hotword boost per token (`hotwords_score`); only used with beam search.
    pub boost: f32,
}

/// Rewards longer hypotheses in TDT beam search so sentences after pauses are
/// not dropped (k2-fsa/sherpa-onnx#4084).
const LENGTH_REWARD: &str = "0.5";

pub struct Engine {
    recognizer: OfflineRecognizer,
    decoding: Decoding,
    /// The model ships `bpe.vocab`, so sherpa-onnx can tokenize hotwords.
    hotwords: bool,
}

impl Engine {
    pub fn load(dir: &Path, decoding: Decoding) -> Result<Engine, String> {
        let file = |name: &str| -> Result<Option<String>, String> {
            let path = dir.join(name);
            if !path.is_file() {
                return Err(format!("model file missing: {}", path.display()));
            }
            Ok(Some(path.to_string_lossy().into_owned()))
        };
        let mut config = OfflineRecognizerConfig::default();
        config.model_config.transducer = OfflineTransducerModelConfig {
            encoder: file(ENCODER)?,
            decoder: file(DECODER)?,
            joiner: file(JOINER)?,
        };
        config.model_config.tokens = file(TOKENS)?;
        config.model_config.model_type = Some("nemo_transducer".into());
        config.model_config.num_threads = std::thread::available_parallelism()
            .map(|n| (n.get() - 1).clamp(1, MAX_THREADS) as i32)
            .unwrap_or(MAX_THREADS as i32);
        let mut hotwords = false;
        if decoding.beam_search {
            config.decoding_method = Some("modified_beam_search".into());
            config.hotwords_score = decoding.boost;
            match file(BPE_VOCAB) {
                Ok(vocab) => {
                    config.model_config.modeling_unit = Some("bpe".into());
                    config.model_config.bpe_vocab = vocab;
                    hotwords = true;
                }
                Err(e) => tracing::warn!("dictionary disabled: {e}"),
            }
        }
        let recognizer =
            OfflineRecognizer::create(&config).ok_or("failed to load the speech model")?;
        tracing::info!(
            "decoding: {}",
            if decoding.beam_search {
                "beam search"
            } else {
                "greedy"
            }
        );
        Ok(Engine {
            recognizer,
            decoding,
            hotwords,
        })
    }

    pub fn decoding(&self) -> Decoding {
        self.decoding
    }

    /// Transcribe mono samples; sherpa-onnx resamples to 16 kHz internally.
    /// Returns the recognizer's own text. `dictionary` only matters while the
    /// engine runs beam search, where its terms are preferred (ADR 0011).
    pub fn transcribe(
        &self,
        samples: &[f32],
        sample_rate: u32,
        dictionary: &[Entry],
    ) -> Result<String, String> {
        let hotwords = if self.hotwords {
            crate::dictionary::hotwords(dictionary)
        } else {
            String::new()
        };
        let stream = if hotwords.is_empty() {
            self.recognizer.create_stream()
        } else {
            self.recognizer.create_stream_with_hotwords(&hotwords)
        };
        if self.decoding.beam_search {
            stream.set_option("length_reward", LENGTH_REWARD);
        }
        stream.accept_waveform(sample_rate as i32, &amplified(samples));
        self.recognizer.decode(&stream);
        let result = stream.get_result().ok_or("transcription failed")?;
        Ok(result.text.trim().to_string())
    }
}

/// `samples`, amplified if they are very quiet.
fn amplified(samples: &[f32]) -> Cow<'_, [f32]> {
    let peak = samples.iter().fold(0.0f32, |m, s| m.max(s.abs()));
    if peak == 0.0 || peak >= QUIET_PEAK {
        return Cow::Borrowed(samples);
    }
    let gain = (TARGET_PEAK / peak).min(MAX_GAIN);
    Cow::Owned(samples.iter().map(|s| s * gain).collect())
}

/// Return the model directory, downloading the model first if needed.
/// `progress` receives a value between 0.0 and 1.0.
pub fn ensure_model(models_dir: &Path, progress: impl Fn(f32)) -> Result<PathBuf, String> {
    let target = models_dir.join(MODEL_DIR);
    if target.join(ENCODER).is_file() {
        return Ok(target);
    }
    // The directory gets its final name only when every file is complete.
    // Files of an interrupted download are kept and checked again.
    let staging = models_dir.join(format!("{MODEL_DIR}.part"));
    fs::create_dir_all(&staging).map_err(|e| e.to_string())?;
    let total: u64 = MODEL_FILES.iter().map(|f| f.bytes).sum();
    let mut done = 0;
    for file in &MODEL_FILES {
        let path = staging.join(file.name);
        if !is_complete(&path, file) {
            download(file, &path, |n| progress((done + n) as f32 / total as f32))?;
        }
        done += file.bytes;
    }
    let _ = fs::remove_dir_all(&target);
    fs::rename(&staging, &target).map_err(|e| e.to_string())?;
    Ok(target)
}

/// The file is already there with the right content.
fn is_complete(path: &Path, file: &ModelFile) -> bool {
    if !fs::metadata(path).is_ok_and(|m| m.len() == file.bytes) {
        return false;
    }
    let mut hasher = Sha256::new();
    fs::File::open(path).is_ok_and(|mut f| std::io::copy(&mut f, &mut hasher).is_ok())
        && format!("{:x}", hasher.finalize()) == file.sha256
}

/// Download one file and check its hash. `progress` receives the bytes so
/// far, about once per MB.
fn download(file: &ModelFile, dest: &Path, progress: impl Fn(u64)) -> Result<(), String> {
    let url = format!("{MODEL_URL}/{}", file.name);
    tracing::info!("downloading {url}");
    progress(0);
    let err = |e: &dyn std::fmt::Display| format!("downloading model: {e}");
    let mut response = ureq::get(&url).call().map_err(|e| err(&e))?;
    let mut reader = response.body_mut().as_reader();
    let mut out = fs::File::create(dest).map_err(|e| err(&e))?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 1 << 16];
    let (mut done, mut reported) = (0u64, 0u64);
    loop {
        let n = reader.read(&mut buf).map_err(|e| err(&e))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
        out.write_all(&buf[..n]).map_err(|e| err(&e))?;
        done += n as u64;
        if done - reported >= 1 << 20 {
            reported = done;
            progress(done);
        }
    }
    out.flush().map_err(|e| err(&e))?;
    let hash = format!("{:x}", hasher.finalize());
    if hash != file.sha256 {
        let _ = fs::remove_file(dest);
        return Err(format!(
            "model checksum mismatch for {} (got {hash})",
            file.name
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_quiet_recordings_are_amplified() {
        let loud = [0.0, 0.3, -0.4];
        assert_eq!(amplified(&loud).as_ref(), loud);
        assert_eq!(amplified(&[0.0, 0.05, -0.1]).as_ref(), [0.0, 0.25, -0.5]);
        assert_eq!(amplified(&[0.0, 0.0]).as_ref(), [0.0, 0.0]);
        assert_eq!(amplified(&[0.0001]).as_ref(), [0.0001 * MAX_GAIN]);
    }

    /// Downloads the real model (about 670 MB):
    /// `JABBERWRITE_TEST_MODELS_DIR=<dir> cargo test downloads_model -- --ignored`
    #[test]
    #[ignore]
    fn downloads_model() {
        let dir =
            std::env::var("JABBERWRITE_TEST_MODELS_DIR").expect("JABBERWRITE_TEST_MODELS_DIR");
        let last = std::cell::Cell::new(0.0);
        let model = ensure_model(Path::new(&dir), |p| {
            assert!((last.get()..=1.0).contains(&p), "{p} after {}", last.get());
            last.set(p);
        })
        .unwrap();
        for file in &MODEL_FILES {
            assert!(is_complete(&model.join(file.name), file), "{}", file.name);
        }
    }
}
