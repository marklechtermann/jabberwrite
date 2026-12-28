//! Recognizes a dictation while it is still being spoken (ADR 0017): every
//! part that ended with a pause is recognized in the background, so only the
//! last one is left when the user stops.

use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::Duration;

use crate::audio::{Audio, Tap};
use crate::dictionary::Entry;
use crate::segment::Segmenter;
use crate::stt::Engine;

const POLL: Duration = Duration::from_millis(100);

/// Recognition of a running recording on its own thread. Dropping it ends
/// the thread without a result.
pub struct Live {
    finish: mpsc::Sender<Audio>,
    worker: JoinHandle<Result<String, String>>,
}

impl Live {
    /// `on_text` receives the whole text so far whenever a part is done.
    pub fn start(
        tap: Tap,
        engine: Arc<Engine>,
        dictionary: Vec<Entry>,
        on_text: impl Fn(&str) + Send + 'static,
    ) -> Result<Live, String> {
        let (finish, finished) = mpsc::channel::<Audio>();
        let worker = std::thread::Builder::new()
            .name("recognition".into())
            .spawn(move || {
                let mut transcriber = Transcriber::new(engine, dictionary, tap.sample_rate());
                let mut read = 0;
                loop {
                    match finished.recv_timeout(POLL) {
                        Ok(audio) => {
                            transcriber.feed(audio.samples.get(read..).unwrap_or_default())?;
                            return transcriber.finish();
                        }
                        Err(RecvTimeoutError::Disconnected) => return Ok(String::new()),
                        Err(RecvTimeoutError::Timeout) => {
                            let samples = tap.samples_since(read);
                            read += samples.len();
                            if transcriber.feed(&samples)? {
                                on_text(&transcriber.text());
                            }
                        }
                    }
                }
            })
            .map_err(|e| e.to_string())?;
        Ok(Live { finish, worker })
    }

    /// Recognize what is left of the complete recording and return the text.
    pub fn finish(self, audio: Audio) -> Result<String, String> {
        // Fails only if the worker ended early; its error comes from `join`.
        let _ = self.finish.send(audio);
        self.worker
            .join()
            .map_err(|_| "recognition panicked".to_string())?
    }
}

/// Recognizes audio part by part.
struct Transcriber {
    engine: Arc<Engine>,
    dictionary: Vec<Entry>,
    sample_rate: u32,
    segmenter: Segmenter,
    /// Samples of the part that has not ended yet.
    samples: Vec<f32>,
    parts: Vec<String>,
}

impl Transcriber {
    fn new(engine: Arc<Engine>, dictionary: Vec<Entry>, sample_rate: u32) -> Transcriber {
        Transcriber {
            engine,
            dictionary,
            sample_rate,
            segmenter: Segmenter::new(sample_rate),
            samples: Vec::new(),
            parts: Vec::new(),
        }
    }

    /// Add samples and recognize the parts that ended; true if text was added.
    fn feed(&mut self, samples: &[f32]) -> Result<bool, String> {
        self.samples.extend_from_slice(samples);
        let before = self.parts.len();
        for cut in self.segmenter.push(samples) {
            let part: Vec<f32> = self.samples.drain(..cut.len).collect();
            if cut.speech {
                self.recognize(&part)?;
            }
        }
        Ok(self.parts.len() > before)
    }

    fn finish(mut self) -> Result<String, String> {
        // A silent rest is skipped, since the model may invent a word for it.
        // Without any text yet the level says too little, so it is tried.
        if self.parts.is_empty() || self.segmenter.speech() {
            let rest = std::mem::take(&mut self.samples);
            self.recognize(&rest)?;
        }
        Ok(self.text())
    }

    fn recognize(&mut self, samples: &[f32]) -> Result<(), String> {
        let started = std::time::Instant::now();
        let text = self
            .engine
            .transcribe(samples, self.sample_rate, &self.dictionary)?;
        tracing::info!(
            "recognized {:.1}s of audio in {:.2}s",
            samples.len() as f32 / self.sample_rate as f32,
            started.elapsed().as_secs_f32()
        );
        if !text.is_empty() {
            self.parts.push(text);
        }
        Ok(())
    }

    fn text(&self) -> String {
        join(&self.parts)
    }
}

/// Join the texts of consecutive parts. The model may end a part with a
/// period although the speaker only paused; if the next part goes on in
/// lowercase, that period is dropped.
fn join(parts: &[String]) -> String {
    let mut text = String::new();
    for part in parts {
        if part.starts_with(char::is_lowercase) && text.ends_with('.') && !text.ends_with("..") {
            text.pop();
        }
        if !text.is_empty() {
            text.push(' ');
        }
        text.push_str(part);
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stt::Decoding;
    use std::path::{Path, PathBuf};
    use std::time::Instant;

    fn words(text: &str) -> Vec<String> {
        text.split(|c: char| !c.is_alphanumeric())
            .filter(|w| !w.is_empty())
            .map(str::to_lowercase)
            .collect()
    }

    /// Word errors of `text` against `reference`.
    fn errors(text: &str, reference: &str) -> usize {
        let (a, b) = (words(text), words(reference));
        let mut row: Vec<usize> = (0..=b.len()).collect();
        for (i, x) in a.iter().enumerate() {
            let mut diagonal = row[0];
            row[0] = i + 1;
            for (j, y) in b.iter().enumerate() {
                let replace = diagonal + usize::from(x != y);
                diagonal = row[j + 1];
                row[j + 1] = replace.min(row[j] + 1).min(diagonal + 1);
            }
        }
        row[b.len()]
    }

    /// Compare models on your own recordings:
    ///
    /// `JABBERWRITE_TEST_MODELS=<dir>:<dir> JABBERWRITE_TEST_WAVS=<dir> cargo test --release compare_models -- --ignored --nocapture`
    ///
    /// Every `x.wav` is recognized as a whole and in parts, as during a
    /// dictation. With the correct text in `x.txt` word errors are counted.
    /// `JABBERWRITE_TEST_DICTIONARY=Term/Other term=spoken form` applies a
    /// dictionary; `JABBERWRITE_TEST_HOTWORDS=1` also uses beam search.
    #[test]
    #[ignore]
    fn compare_models() {
        let env = |name: &str| std::env::var(name).unwrap_or_default();
        let models = std::env::var("JABBERWRITE_TEST_MODELS").expect("JABBERWRITE_TEST_MODELS");
        let wavs = std::env::var("JABBERWRITE_TEST_WAVS").expect("JABBERWRITE_TEST_WAVS");
        let dictionary: Vec<Entry> = env("JABBERWRITE_TEST_DICTIONARY")
            .split('/')
            .filter(|t| !t.is_empty())
            .map(|t| match t.split_once('=') {
                Some((term, spoken)) => Entry {
                    term: term.into(),
                    sounds_like: vec![spoken.into()],
                },
                None => Entry::new(t),
            })
            .collect();
        let decoding = Decoding {
            beam_search: !env("JABBERWRITE_TEST_HOTWORDS").is_empty(),
            boost: crate::config::DEFAULT_DICTIONARY_BOOST,
        };
        let mut files: Vec<PathBuf> = std::fs::read_dir(&wavs)
            .expect("read wav directory")
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|e| e == "wav"))
            .collect();
        files.sort();
        assert!(!files.is_empty(), "no .wav files in {wavs}");

        for model in std::env::split_paths(&models) {
            println!("\n=== {}", model.display());
            let engine = Arc::new(Engine::load(Path::new(&model), decoding).unwrap());
            let (mut total, mut whole_errors, mut part_errors) = (0, 0, 0);
            for path in &files {
                let wave = sherpa_onnx::Wave::read(&path.to_string_lossy()).expect("read wav");
                let (samples, rate) = (wave.samples(), wave.sample_rate() as u32);
                let started = Instant::now();
                let whole = engine.transcribe(samples, rate, &dictionary).unwrap();
                let whole = crate::dictionary::apply(&whole, &dictionary);
                let whole_secs = started.elapsed().as_secs_f32();

                let mut transcriber = Transcriber::new(engine.clone(), dictionary.clone(), rate);
                for chunk in samples.chunks(rate as usize / 10) {
                    transcriber.feed(chunk).unwrap();
                }
                let started = Instant::now();
                let done = transcriber.parts.len();
                let parts = transcriber.finish().unwrap();
                let parts = crate::dictionary::apply(&parts, &dictionary);
                println!(
                    "{} ({:.0}s)\n  whole, {whole_secs:.1}s wait: {whole}\n  {} parts, {:.1}s wait: {parts}",
                    path.file_name().unwrap().to_string_lossy(),
                    samples.len() as f32 / rate as f32,
                    done + 1,
                    started.elapsed().as_secs_f32(),
                );
                if let Ok(reference) = std::fs::read_to_string(path.with_extension("txt")) {
                    total += words(&reference).len();
                    whole_errors += errors(&whole, &reference);
                    part_errors += errors(&parts, &reference);
                }
            }
            if total > 0 {
                let percent = |n: usize| n as f32 * 100.0 / total as f32;
                println!(
                    "--- word errors: whole {:.1}%, in parts {:.1}% ({total} words)",
                    percent(whole_errors),
                    percent(part_errors)
                );
            }
        }
    }

    #[test]
    fn joins_parts_without_a_wrong_period() {
        let join = |parts: &[&str]| -> String {
            super::join(&parts.iter().map(|p| p.to_string()).collect::<Vec<_>>())
        };
        assert_eq!(
            join(&["Das ist gut.", "Und das auch."]),
            "Das ist gut. Und das auch."
        );
        assert_eq!(
            join(&["Das ist gut.", "und das auch."]),
            "Das ist gut und das auch."
        );
        assert_eq!(join(&["Also...", "weiter."]), "Also... weiter.");
        assert_eq!(join(&["Allein."]), "Allein.");
        assert_eq!(join(&[]), "");
    }

    #[test]
    fn counts_word_errors() {
        assert_eq!(errors("Das ist ein Test.", "das ist ein test"), 0);
        assert_eq!(errors("Das ein Text", "Das ist ein Test"), 2);
    }
}
