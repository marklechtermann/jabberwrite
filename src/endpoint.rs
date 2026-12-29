//! End-of-speech detection for the dictionary wizard's hands-free takes
//! (ADR 0014): wait for speech, then end the take after a short pause.
//!
//! Energy based: the first frames estimate the room's noise floor, and a
//! frame counts as speech when its level is clearly above it. Good enough for
//! a single word spoken close to the microphone; dictation itself still ends
//! with the hotkey.

/// Length of one analysis frame.
const FRAME_SECS: f32 = 0.03;
/// Frames at the start that only estimate the noise floor.
const WARMUP_SECS: f32 = 0.2;
/// Speech starts after this much audio above the threshold, so a click or a
/// short knock does not start a take.
const START_SECS: f32 = 0.09;
/// A pause this long after speech ends the take.
const END_SECS: f32 = 0.7;
/// A take never runs longer than this once speech started.
const MAX_SPEECH_SECS: f32 = 6.0;
/// Without any speech, the take gives up after this long.
const NO_SPEECH_SECS: f32 = 10.0;
/// Speech must be this many times louder than the noise floor (RMS).
const NOISE_FACTOR: f32 = 3.0;
/// Lowest speech threshold (RMS), for very quiet rooms.
const MIN_THRESHOLD: f32 = 0.008;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    /// No speech yet.
    Waiting,
    /// Speech is going on.
    Speaking,
    /// Speech was followed by a pause: stop and recognize.
    Done,
    /// Nothing was said for too long.
    NoSpeech,
}

pub struct Endpointer {
    frame_len: usize,
    pending: Vec<f32>,
    frames: usize,
    warmup_frames: usize,
    start_frames: usize,
    end_frames: usize,
    max_speech_frames: usize,
    no_speech_frames: usize,
    noise: f32,
    loud_run: usize,
    quiet_run: usize,
    speech_frames: usize,
    level: f32,
    state: State,
}

impl Endpointer {
    pub fn new(sample_rate: u32) -> Endpointer {
        let frames = |secs: f32| (secs / FRAME_SECS).round() as usize;
        Endpointer {
            frame_len: ((sample_rate as f32 * FRAME_SECS) as usize).max(1),
            pending: Vec::new(),
            frames: 0,
            warmup_frames: frames(WARMUP_SECS),
            start_frames: frames(START_SECS),
            end_frames: frames(END_SECS),
            max_speech_frames: frames(MAX_SPEECH_SECS),
            no_speech_frames: frames(NO_SPEECH_SECS),
            noise: f32::MAX,
            loud_run: 0,
            quiet_run: 0,
            speech_frames: 0,
            level: 0.0,
            state: State::Waiting,
        }
    }

    /// RMS of the last full frame, for a level meter.
    pub fn level(&self) -> f32 {
        self.level
    }

    /// Feed new samples; returns the state after them. `Done` and `NoSpeech`
    /// are final.
    pub fn push(&mut self, samples: &[f32]) -> State {
        self.pending.extend_from_slice(samples);
        let mut start = 0;
        while self.pending.len() - start >= self.frame_len
            && matches!(self.state, State::Waiting | State::Speaking)
        {
            let frame = &self.pending[start..start + self.frame_len];
            let rms = (frame.iter().map(|s| s * s).sum::<f32>() / frame.len() as f32).sqrt();
            self.frame(rms);
            start += self.frame_len;
        }
        self.pending.drain(..start);
        self.state
    }

    fn threshold(&self) -> f32 {
        (self.noise * NOISE_FACTOR).max(MIN_THRESHOLD)
    }

    fn frame(&mut self, rms: f32) {
        self.frames += 1;
        self.level = rms;
        if self.frames <= self.warmup_frames {
            self.noise = self.noise.min(rms);
            return;
        }
        let loud = rms > self.threshold();
        match self.state {
            State::Waiting => {
                if loud {
                    self.loud_run += 1;
                    if self.loud_run >= self.start_frames {
                        self.state = State::Speaking;
                        self.speech_frames = self.loud_run;
                        self.quiet_run = 0;
                    }
                } else {
                    self.loud_run = 0;
                    // Follow a slowly changing background noise.
                    self.noise = self.noise * 0.95 + rms * 0.05;
                    if self.frames >= self.no_speech_frames {
                        self.state = State::NoSpeech;
                    }
                }
            }
            State::Speaking => {
                self.speech_frames += 1;
                self.quiet_run = if loud { 0 } else { self.quiet_run + 1 };
                if self.quiet_run >= self.end_frames || self.speech_frames >= self.max_speech_frames
                {
                    self.state = State::Done;
                }
            }
            State::Done | State::NoSpeech => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: u32 = 16000;

    /// A sine tone (speech stand-in) or low noise (room) of `secs` seconds.
    fn signal(secs: f32, amplitude: f32) -> Vec<f32> {
        let n = (secs * RATE as f32) as usize;
        (0..n)
            .map(|i| amplitude * (i as f32 * 0.07).sin())
            .collect()
    }

    fn run(parts: &[(f32, f32)]) -> State {
        let mut endpoint = Endpointer::new(RATE);
        let mut state = State::Waiting;
        for &(secs, amplitude) in parts {
            // Fed in small chunks, like the polling loop does.
            for chunk in signal(secs, amplitude).chunks(480) {
                state = endpoint.push(chunk);
            }
        }
        state
    }

    #[test]
    fn waits_for_speech() {
        assert_eq!(run(&[(1.0, 0.002)]), State::Waiting);
    }

    #[test]
    fn speech_then_pause_ends_the_take() {
        assert_eq!(run(&[(0.5, 0.002), (0.6, 0.2)]), State::Speaking);
        assert_eq!(
            run(&[(0.5, 0.002), (0.6, 0.2), (0.4, 0.002)]),
            State::Speaking
        );
        assert_eq!(run(&[(0.5, 0.002), (0.6, 0.2), (0.8, 0.002)]), State::Done);
    }

    #[test]
    fn short_gap_inside_a_word_does_not_end_it() {
        assert_eq!(
            run(&[(0.5, 0.002), (0.3, 0.2), (0.3, 0.002), (0.3, 0.2)]),
            State::Speaking
        );
    }

    #[test]
    fn a_click_is_not_speech() {
        assert_eq!(
            run(&[(0.5, 0.002), (0.03, 0.5), (1.0, 0.002)]),
            State::Waiting
        );
    }

    #[test]
    fn gives_up_without_speech() {
        assert_eq!(run(&[(NO_SPEECH_SECS + 0.1, 0.002)]), State::NoSpeech);
    }

    #[test]
    fn long_speech_is_cut() {
        assert_eq!(
            run(&[(0.5, 0.002), (MAX_SPEECH_SECS + 0.5, 0.2)]),
            State::Done
        );
    }

    #[test]
    fn noisy_room_raises_the_threshold() {
        // Steady noise at 0.02 RMS is not speech, speech well above it is.
        assert_eq!(run(&[(2.0, 0.03)]), State::Waiting);
        assert_eq!(run(&[(0.5, 0.03), (0.5, 0.3), (0.8, 0.03)]), State::Done);
    }
}
