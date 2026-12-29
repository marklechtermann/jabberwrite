//! Splits a running dictation at pauses, so finished parts can be recognized
//! while the user is still speaking (ADR 0017).
//!
//! Energy based, like `endpoint`, but relative to how loud the speaker is:
//! dictation may start with speech right away and the microphone may be quiet,
//! so there is no fixed threshold and no warm-up.

const FRAME_SECS: f32 = 0.03;
/// Parts are at least this long: the model needs context, and a cut in the
/// middle of a sentence can put a wrong period there.
const MIN_SECS: f32 = 8.0;
/// Pause that ends a part, by the length the part has reached. The longer it
/// gets, the shorter a pause is enough; the model gets worse on long audio.
const PAUSES: [(f32, f32); 3] = [(MIN_SECS, 0.7), (15.0, 0.35), (20.0, 0.2)];
/// Without any pause a part is cut at its quietest moment.
const MAX_SECS: f32 = 28.0;
/// How far back that moment may be.
const SEARCH_SECS: f32 = 10.0;
/// Length of the quietest moment.
const DIP_SECS: f32 = 0.2;
/// Silence kept in front of the next part.
const LEAD_SECS: f32 = 0.35;
/// Consecutive frames above the threshold that count as speech.
const SPEECH_FRAMES: usize = 4;

/// The part that just ended.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Cut {
    /// Number of samples in the part.
    pub len: usize,
    /// Whether anything was said in it.
    pub speech: bool,
}

pub struct Segmenter {
    frame_len: usize,
    pending: Vec<f32>,
    /// RMS of every frame of the current part.
    frames: Vec<f32>,
    /// Level of the loudest syllable so far.
    loudest: f32,
}

fn frames(secs: f32) -> usize {
    (secs / FRAME_SECS).round() as usize
}

impl Segmenter {
    pub fn new(sample_rate: u32) -> Segmenter {
        Segmenter {
            frame_len: ((sample_rate as f32 * FRAME_SECS) as usize).max(1),
            pending: Vec::new(),
            frames: Vec::new(),
            loudest: 0.0,
        }
    }

    /// Feed new samples; returns the parts that ended in them, in order.
    pub fn push(&mut self, samples: &[f32]) -> Vec<Cut> {
        self.pending.extend_from_slice(samples);
        let pending = std::mem::take(&mut self.pending);
        let mut chunks = pending.chunks_exact(self.frame_len);
        let mut cuts = Vec::new();
        for frame in &mut chunks {
            let rms = (frame.iter().map(|s| s * s).sum::<f32>() / frame.len() as f32).sqrt();
            self.frames.push(rms);
            // Averaged over a syllable, so a click does not count as loud.
            let last = &self.frames[self.frames.len().saturating_sub(5)..];
            self.loudest = self.loudest.max(last.iter().sum::<f32>() / 5.0);
            if let Some(at) = self.cut_position() {
                cuts.push(Cut {
                    len: at * self.frame_len,
                    speech: self.has_speech(at),
                });
                self.frames.drain(..at);
                // Remembered, so that a part with only background noise is
                // not taken for speech; halved in case the speaker got quieter.
                self.loudest *= 0.5;
            }
        }
        self.pending = chunks.remainder().to_vec();
        cuts
    }

    /// Whether anything was said in the part that has not ended yet.
    pub fn speech(&self) -> bool {
        self.has_speech(self.frames.len())
    }

    fn has_speech(&self, end: usize) -> bool {
        let threshold = self.threshold();
        self.frames[..end]
            .windows(SPEECH_FRAMES)
            .any(|w| w.iter().all(|rms| *rms > threshold))
    }

    /// Frames below this are a pause: well below the speaker's voice, but
    /// above the background noise.
    fn threshold(&self) -> f32 {
        let mut sorted = self.frames.clone();
        sorted.sort_by(f32::total_cmp);
        let noise = sorted.get(sorted.len() / 10).copied().unwrap_or(0.0);
        (self.loudest * 0.1)
            .max(noise * 2.0)
            .min(self.loudest * 0.3)
    }

    fn cut_position(&self) -> Option<usize> {
        let len = self.frames.len();
        let (_, pause) = PAUSES.iter().rfind(|(secs, _)| len >= frames(*secs))?;
        let threshold = self.threshold();
        let quiet = self
            .frames
            .iter()
            .rev()
            .take_while(|rms| **rms <= threshold)
            .count();
        if quiet >= frames(*pause) {
            return Some(len - (quiet / 2).min(frames(LEAD_SECS)));
        }
        if len < frames(MAX_SECS) {
            return None;
        }
        let from = len - frames(SEARCH_SECS);
        let dip = frames(DIP_SECS);
        let sum = |i: usize| self.frames[i..i + dip].iter().sum::<f32>();
        (from..=len - dip)
            .min_by(|a, b| sum(*a).total_cmp(&sum(*b)))
            .map(|i| i + dip / 2)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: u32 = 16000;

    /// Feed (seconds, amplitude) stretches in small chunks; returns the parts
    /// in seconds and whether they have speech, and the segmenter.
    fn run(parts: &[(f32, f32)]) -> (Vec<(f32, bool)>, Segmenter) {
        let mut segmenter = Segmenter::new(RATE);
        let mut cuts = Vec::new();
        for &(secs, amplitude) in parts {
            let samples: Vec<f32> = (0..(secs * RATE as f32) as usize)
                .map(|i| amplitude * (i as f32 * 0.3).sin())
                .collect();
            for chunk in samples.chunks(1000) {
                for cut in segmenter.push(chunk) {
                    cuts.push((cut.len as f32 / RATE as f32, cut.speech));
                }
            }
        }
        (cuts, segmenter)
    }

    #[test]
    fn short_dictation_is_one_part() {
        let (cuts, segmenter) = run(&[(3.0, 0.2), (1.0, 0.001), (3.0, 0.2)]);
        assert!(cuts.is_empty());
        assert!(segmenter.speech());
    }

    #[test]
    fn cuts_inside_a_clear_pause() {
        let (cuts, _) = run(&[(9.0, 0.2), (1.5, 0.001), (2.0, 0.2)]);
        assert_eq!(cuts.len(), 1);
        assert!(cuts[0].0 > 9.1 && cuts[0].0 < 10.0, "{cuts:?}");
        assert!(cuts[0].1);
    }

    #[test]
    fn a_short_gap_only_cuts_long_parts() {
        assert!(run(&[(9.0, 0.2), (0.4, 0.001), (3.0, 0.2)]).0.is_empty());
        assert_eq!(run(&[(16.0, 0.2), (0.5, 0.001), (3.0, 0.2)]).0.len(), 1);
    }

    #[test]
    fn quiet_microphone_and_noise_work_the_same() {
        assert_eq!(run(&[(9.0, 0.002), (1.0, 0.00005)]).0.len(), 1);
        assert_eq!(run(&[(9.0, 0.2), (1.0, 0.02)]).0.len(), 1);
    }

    #[test]
    fn endless_speech_is_cut_at_the_quietest_moment() {
        let (cuts, _) = run(&[(22.0, 0.2), (0.15, 0.08), (8.0, 0.2)]);
        assert_eq!(cuts.len(), 1);
        assert!((cuts[0].0 - 22.07).abs() < 0.2, "{cuts:?}");
    }

    #[test]
    fn silence_after_speech_has_no_speech() {
        let (cuts, segmenter) = run(&[(9.0, 0.2), (15.0, 0.001)]);
        assert!(cuts[0].1);
        assert!(cuts[1..].iter().all(|c| !c.1), "{cuts:?}");
        assert!(!segmenter.speech());
    }
}
