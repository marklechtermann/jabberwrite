//! Application state machine: idle → recording → processing → idle.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex, OnceLock, RwLock};
use std::thread::JoinHandle;
use std::time::Duration;

use crate::audio::Recording;
use crate::config::Config;
use crate::cue::{self, Cue};
use crate::dictionary::Entry as Term;
use crate::history::{Entry, History};
use crate::keys::Shortcut;
use crate::live::Live;
use crate::paste::Clipboard;
use crate::stt::{Decoding, Engine};
use crate::update;
use crate::{overlay, paste, ui};

/// Recordings shorter than this are treated as accidental taps.
const MIN_RECORDING_SECS: f32 = 0.3;

/// What happens with the text of a recording.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Purpose {
    /// Hotkey dictation: dictionary applied, logged, pasted.
    Dictation,
    /// Test recording from Settings: dictionary applied, logged, not pasted.
    Test,
    /// Dictionary wizard take: the recognizer's own text, without dictionary
    /// and not logged, so existing entries do not hide what the model writes.
    /// No overlay and no sound cues: the wizard shows the state itself, and
    /// the start cue would be heard as speech (ADR 0014).
    Raw,
}

/// Outcome of a hands-free wizard take.
#[derive(Clone, Debug, PartialEq)]
pub enum Take {
    /// The recognizer's raw text.
    Text(String),
    /// Speech was heard, but nothing was recognized.
    Empty,
    /// Nothing was said before the take gave up.
    NoSpeech,
    /// Cancelled by the wizard.
    Cancelled,
}

/// What a running take is doing.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Listening {
    /// Nobody has spoken yet.
    Waiting,
    Speaking,
    Recognizing,
}

/// The running recording and what to do with its text.
struct Active {
    recording: Recording,
    purpose: Purpose,
    /// Recognizes finished parts already while recording (ADR 0017); not
    /// used for the wizard's single words.
    live: Option<Live>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    Loading,
    Idle,
    Recording,
    Processing,
}

pub struct Paths {
    pub config: PathBuf,
    pub logs: PathBuf,
    pub models: PathBuf,
    pub history: PathBuf,
    /// Contains all but the config.
    pub data: PathBuf,
    /// Restore token of the Wayland RemoteDesktop portal (ADR 0007).
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    pub portal_token: PathBuf,
}

pub struct App {
    pub paths: Paths,
    history: History,
    pub config: Mutex<Config>,
    pub config_error: Option<String>,
    phase: Mutex<Phase>,
    recording: Mutex<Option<Active>>,
    /// Replaced in the background when the decoding changes; a running
    /// recognition keeps its own reference until it is done.
    engine: RwLock<Option<Arc<Engine>>>,
    model_dir: OnceLock<PathBuf>,
    /// Serializes engine reloads.
    reload: Mutex<()>,
    clipboard: Mutex<Option<Clipboard>>,
    status: Mutex<String>,
    pub update: update::State,
    updating: AtomicBool,
    /// A hands-free take is running; `take_cancel` ends it.
    taking: AtomicBool,
    take_cancel: AtomicBool,
}

impl App {
    pub fn new(paths: Paths, config: Config, config_error: Option<String>) -> App {
        App {
            history: History::new(paths.history.clone()),
            paths,
            config: Mutex::new(config),
            config_error,
            phase: Mutex::new(Phase::Loading),
            recording: Mutex::new(None),
            engine: RwLock::new(None),
            model_dir: OnceLock::new(),
            reload: Mutex::new(()),
            clipboard: Mutex::new(None),
            status: Mutex::new("Starting".into()),
            update: update::State::default(),
            updating: AtomicBool::new(false),
            taking: AtomicBool::new(false),
            take_cancel: AtomicBool::new(false),
        }
    }

    /// Claim the app for an update: refused while dictating or while another update runs.
    /// The hotkey is ignored until `end_update`.
    pub fn begin_update(&self) -> Result<(), String> {
        let phase = self.phase.lock().unwrap();
        if matches!(*phase, Phase::Recording | Phase::Processing) {
            return Err("Finish the current dictation before updating.".into());
        }
        self.updating
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .map(|_| ())
            .map_err(|_| "An update is already being installed.".to_string())
    }

    pub fn end_update(&self) {
        self.updating.store(false, Ordering::SeqCst);
    }

    pub fn status(&self) -> String {
        self.status.lock().unwrap().clone()
    }

    pub fn set_status(&self, status: &str) {
        *self.status.lock().unwrap() = status.to_string();
        ui::status_changed(status);
    }

    /// Download (if needed) and load the model. Runs on a background thread.
    /// The overlay shows the progress and hides once the model is ready.
    pub fn load_model(self: &Arc<Self>) {
        // Bind first: a lock guard in the match scrutinee would be held during the download.
        let model_path = self.config.lock().unwrap().model_path.clone();
        let dir = match model_path {
            Some(dir) => Ok(dir),
            None => crate::stt::ensure_model(&self.paths.models, |p| {
                overlay::show(overlay::State::Downloading(p));
                self.set_status(&format!("Downloading model {:.0}%", p * 100.0))
            }),
        };
        let loaded = dir.and_then(|d| {
            overlay::show(overlay::State::Loading);
            self.set_status("Loading model");
            let _ = self.model_dir.set(d.clone());
            Engine::load(&d, self.decoding())
        });
        match loaded {
            Ok(engine) => {
                *self.engine.write().unwrap() = Some(Arc::new(engine));
                *self.phase.lock().unwrap() = Phase::Idle;
                overlay::hide();
                self.set_status("Ready");
                tracing::info!("model loaded");
                // The dictionary may have changed while the model was loading.
                self.reload_engine();
            }
            // Shows the error badge briefly; the message stays in the tray.
            Err(e) => self.fail(e),
        }
    }

    /// Decoding wanted by the current config: beam search only for hotwords,
    /// since it is about three times slower (ADR 0011).
    fn decoding(&self) -> Decoding {
        let config = self.config.lock().unwrap();
        Decoding {
            beam_search: config.dictionary_hotwords
                && crate::dictionary::has_hotwords(&config.dictionary),
            boost: config.dictionary_boost,
        }
    }

    /// Reload the model if the wanted decoding differs from the loaded one.
    /// Blocks while loading; dictation keeps using the old engine meanwhile.
    fn reload_engine(self: &Arc<Self>) {
        let _guard = self.reload.lock().unwrap();
        let wanted = self.decoding();
        let current = self.engine.read().unwrap().clone();
        let (Some(current), Some(dir)) = (current, self.model_dir.get()) else {
            return; // Not loaded yet; load_model checks again when done.
        };
        if current.decoding().beam_search == wanted.beam_search {
            return;
        }
        self.set_status("Loading model");
        match Engine::load(dir, wanted) {
            Ok(engine) => {
                *self.engine.write().unwrap() = Some(Arc::new(engine));
                self.set_status("Ready");
            }
            Err(e) => self.fail(e),
        }
    }

    /// Hotkey handler. Never call on the hook thread; it may block briefly.
    pub fn toggle(self: &Arc<Self>) {
        let phase = *self.phase.lock().unwrap();
        match phase {
            Phase::Idle => self.start(Purpose::Dictation),
            Phase::Recording => {
                self.stop();
            }
            Phase::Loading | Phase::Processing => {}
        }
    }

    /// Start recording if idle; `purpose` decides what happens with the text
    /// when the recording stops.
    pub fn start(self: &Arc<Self>, purpose: Purpose) {
        let mut phase = self.phase.lock().unwrap();
        if self.updating.load(Ordering::SeqCst) || *phase != Phase::Idle {
            return;
        }
        let started = Recording::start().and_then(|recording| {
            let live = match purpose {
                Purpose::Raw => None,
                Purpose::Dictation | Purpose::Test => Some(self.start_live(&recording)?),
            };
            Ok(Active {
                recording,
                purpose,
                live,
            })
        });
        match started {
            Ok(active) => {
                *self.recording.lock().unwrap() = Some(active);
                *phase = Phase::Recording;
                if purpose != Purpose::Raw {
                    overlay::show(overlay::State::Recording);
                    self.cue(Cue::Start);
                }
            }
            Err(e) => self.fail(e),
        }
    }

    /// Recognize `recording` while it runs; finished parts appear in the
    /// overlay's preview.
    fn start_live(self: &Arc<Self>, recording: &Recording) -> Result<Live, String> {
        let engine = self.engine.read().unwrap().clone();
        let engine = engine.ok_or("model not loaded")?;
        let (dictionary, preview) = {
            let config = self.config.lock().unwrap();
            (config.dictionary.clone(), config.show_preview)
        };
        Live::start(recording.tap(), engine, dictionary.clone(), move |text| {
            if preview {
                overlay::preview(&crate::dictionary::apply(text, &dictionary));
            }
        })
    }

    /// Stop recording and recognize in the background. The handle yields the
    /// recognized text; `None` if nothing was recording.
    pub fn stop(self: &Arc<Self>) -> Option<JoinHandle<Result<Option<String>, String>>> {
        let mut phase = self.phase.lock().unwrap();
        if *phase != Phase::Recording {
            return None;
        }
        let active = self.recording.lock().unwrap().take()?;
        *phase = Phase::Processing;
        if active.purpose != Purpose::Raw {
            overlay::show(overlay::State::Processing);
        }
        let app = self.clone();
        Some(std::thread::spawn(move || app.finish(active)))
    }

    fn finish(self: &Arc<Self>, active: Active) -> Result<Option<String>, String> {
        let result = self.transcribe(active);
        *self.phase.lock().unwrap() = Phase::Idle;
        match &result {
            Ok(_) => overlay::hide(),
            Err(e) => self.fail(e.clone()),
        }
        result
    }

    fn transcribe(&self, active: Active) -> Result<Option<String>, String> {
        let Active {
            recording,
            purpose,
            live,
        } = active;
        let audio = recording.stop();
        // After the microphone is closed, so the cue is not recorded.
        if purpose != Purpose::Raw {
            self.cue(Cue::Stop);
        }
        let audio = audio?;
        if audio.duration_secs() < MIN_RECORDING_SECS {
            return Ok(None);
        }
        if audio.is_silent() {
            return Err("the microphone delivered only silence; check the input device".into());
        }
        let Some(live) = live else {
            let engine = self.engine.read().unwrap().clone();
            let engine = engine.ok_or("model not loaded")?;
            let text = engine.transcribe(&audio.samples, audio.sample_rate, &[])?;
            return Ok(Some(text).filter(|t| !t.is_empty()));
        };
        let secs = audio.duration_secs();
        let started = std::time::Instant::now();
        let text = live.finish(audio)?;
        tracing::info!(
            "transcribed {secs:.1}s of audio, {:.2}s after the end",
            started.elapsed().as_secs_f32()
        );
        // On the whole text, since a term may span two parts.
        let text = crate::dictionary::apply(&text, &self.config.lock().unwrap().dictionary);
        if text.is_empty() {
            return Ok(None);
        }

        // Logged before pasting so the text survives a failed paste.
        match self.history.append(&text) {
            Ok(entry) => ui::history_added(entry),
            Err(e) => tracing::error!("{e}"),
        }

        if purpose == Purpose::Dictation {
            self.paste_text(&text)?;
        }
        Ok(Some(text))
    }

    pub fn is_recording(&self) -> bool {
        *self.phase.lock().unwrap() == Phase::Recording
    }

    /// Stop a recording without recognizing it.
    fn discard(&self) {
        let mut phase = self.phase.lock().unwrap();
        if *phase != Phase::Recording {
            return;
        }
        if let Some(active) = self.recording.lock().unwrap().take() {
            let _ = active.recording.stop();
        }
        *phase = Phase::Idle;
    }

    /// One hands-free wizard take (ADR 0014): record raw, wait for speech,
    /// stop after a short pause and return the recognizer's own text.
    /// Blocks until the take is over.
    pub fn take(self: &Arc<Self>) -> Result<Take, String> {
        if self.taking.swap(true, Ordering::SeqCst) {
            return Err("A take is already running.".into());
        }
        self.take_cancel.store(false, Ordering::SeqCst);
        let result = self.run_take();
        self.taking.store(false, Ordering::SeqCst);
        result
    }

    fn run_take(self: &Arc<Self>) -> Result<Take, String> {
        self.start(Purpose::Raw);
        let tap = match self.recording.lock().unwrap().as_ref() {
            Some(active) if active.purpose == Purpose::Raw => active.recording.tap(),
            _ => return Err("Cannot record right now. Is the model still loading?".into()),
        };
        let mut endpoint = crate::endpoint::Endpointer::new(tap.sample_rate());
        let mut read = 0;
        let mut loudest = 0.0f32;
        loop {
            std::thread::sleep(Duration::from_millis(40));
            if self.take_cancel.load(Ordering::SeqCst) {
                self.discard();
                return Ok(Take::Cancelled);
            }
            if self.recording.lock().unwrap().is_none() {
                return Ok(Take::Cancelled);
            }
            let samples = tap.samples_since(read);
            read += samples.len();
            loudest = samples.iter().fold(loudest, |m, s| m.max(s.abs()));
            match endpoint.push(&samples) {
                crate::endpoint::State::Waiting => {
                    ui::take_progress(Listening::Waiting, endpoint.level())
                }
                crate::endpoint::State::Speaking => {
                    ui::take_progress(Listening::Speaking, endpoint.level())
                }
                crate::endpoint::State::Done => break,
                crate::endpoint::State::NoSpeech => {
                    self.discard();
                    if loudest < 1e-4 {
                        return Err(
                            "The microphone delivered only silence; check the input device.".into(),
                        );
                    }
                    return Ok(Take::NoSpeech);
                }
            }
        }
        ui::take_progress(Listening::Recognizing, 0.0);
        let handle = self.stop().ok_or("The recording was stopped elsewhere.")?;
        let text = handle
            .join()
            .map_err(|_| "recognition panicked".to_string())??;
        Ok(match text {
            Some(text) => Take::Text(text),
            None => Take::Empty,
        })
    }

    fn cue(&self, cue: Cue) {
        if self.config.lock().unwrap().sound_cues {
            cue::play(cue);
        }
    }

    /// Copy to the clipboard and send the paste shortcut to the focused window.
    /// Unless `copy_to_clipboard` is set, the previous clipboard text is
    /// restored afterwards.
    fn paste_text(&self, text: &str) -> Result<(), String> {
        let keep = self.config.lock().unwrap().copy_to_clipboard;
        let previous = if keep { None } else { self.clipboard_text() };
        self.copy(text)?;
        std::thread::sleep(Duration::from_millis(50));

        let result = self.send_paste();
        if let Some(previous) = previous {
            // The target app reads the clipboard asynchronously.
            std::thread::sleep(Duration::from_millis(200));
            if let Err(e) = self.copy(&previous) {
                tracing::warn!("cannot restore clipboard: {e}");
            }
        }
        result
    }

    fn send_paste(&self) -> Result<(), String> {
        let shortcut = Shortcut::parse(&self.config.lock().unwrap().paste_shortcut)?;
        #[cfg(target_os = "linux")]
        if paste::wayland::active() {
            return paste::wayland::send(&shortcut, &self.paths.portal_token);
        }
        let (tx, rx) = mpsc::channel();
        ui::on_main_thread(move || {
            let _ = tx.send(paste::send(&shortcut));
        });
        rx.recv().map_err(|e| e.to_string())?
    }

    fn clipboard_text(&self) -> Option<String> {
        let mut clipboard = self.clipboard.lock().unwrap();
        if clipboard.is_none() {
            *clipboard = Some(Clipboard::new().ok()?);
        }
        clipboard.as_mut().unwrap().get()
    }

    fn copy(&self, text: &str) -> Result<(), String> {
        let mut clipboard = self.clipboard.lock().unwrap();
        if clipboard.is_none() {
            *clipboard = Some(Clipboard::new()?);
        }
        clipboard.as_mut().unwrap().set(text)
    }

    /// Copy the most recent recognized text to the clipboard (tray menu).
    pub fn copy_last_text(self: &Arc<Self>) {
        let result = match self.history.last() {
            Some(entry) => self.copy(&entry.text),
            None => Err("no recognized text yet".into()),
        };
        if let Err(e) = result {
            self.fail(e);
        }
    }

    pub fn clear_history_if_configured(&self) {
        if self.config.lock().unwrap().clear_history_on_exit {
            if let Err(e) = self.history.clear() {
                tracing::error!("{e}");
            }
        }
    }

    fn fail(self: &Arc<Self>, error: String) {
        tracing::error!("{error}");
        self.set_status(&format!("Error: {error}"));
        overlay::show(overlay::State::Error);
        let app = self.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_secs(2));
            if matches!(*app.phase.lock().unwrap(), Phase::Idle | Phase::Loading) {
                overlay::hide();
            }
        });
    }

    /// End a running take without recognizing it.
    pub fn cancel_take(&self) {
        if self.taking.load(Ordering::SeqCst) {
            self.take_cancel.store(true, Ordering::SeqCst);
        }
    }

    // ---- settings ----

    /// Change the config and write it to disk; on failure nothing changes.
    fn save(&self, change: impl FnOnce(&mut Config)) -> Result<(), String> {
        if self.config_error.is_some() {
            return Err("The config file is invalid. Fix it by hand and restart.".into());
        }
        let mut config = self.config.lock().unwrap();
        let mut updated = config.clone();
        change(&mut updated);
        crate::config::save(&self.paths.config, &updated)?;
        *config = updated;
        Ok(())
    }

    /// Validate, persist and apply a new shortcut; returns its normalized form.
    pub fn save_shortcut(&self, shortcut: &str) -> Result<String, String> {
        let shortcut = Shortcut::parse(shortcut)?;
        self.save(|c| c.shortcut = shortcut.to_string())?;
        crate::hotkey::set_shortcut(shortcut);
        tracing::info!("shortcut changed to {shortcut}");
        Ok(shortcut.to_string())
    }

    pub fn save_clear_history_on_exit(&self, enabled: bool) -> Result<(), String> {
        self.save(|c| c.clear_history_on_exit = enabled)
    }

    pub fn save_copy_to_clipboard(&self, enabled: bool) -> Result<(), String> {
        self.save(|c| c.copy_to_clipboard = enabled)
    }

    pub fn save_sound_cues(&self, enabled: bool) -> Result<(), String> {
        self.save(|c| c.sound_cues = enabled)
    }

    pub fn save_show_preview(&self, enabled: bool) -> Result<(), String> {
        self.save(|c| c.show_preview = enabled)
    }

    /// Hotwords need another decoding method, so the model is reloaded in the
    /// background (ADR 0011).
    pub fn save_dictionary_hotwords(self: &Arc<Self>, enabled: bool) -> Result<(), String> {
        self.save(|c| c.dictionary_hotwords = enabled)?;
        let app = self.clone();
        std::thread::spawn(move || app.reload_engine());
        Ok(())
    }

    /// Validate and persist the dictionary; returns the normalized list. With
    /// hotwords enabled, gaining the first or losing the last one reloads the
    /// model in the background (ADR 0011).
    pub fn save_dictionary(self: &Arc<Self>, terms: &[Term]) -> Result<Vec<Term>, String> {
        let terms = crate::dictionary::normalize(terms)?;
        self.save(|c| c.dictionary = terms.clone())?;
        let app = self.clone();
        std::thread::spawn(move || app.reload_engine());
        Ok(terms)
    }

    /// Terms of the saved dictionary that need a spoken form to have an effect.
    pub fn dictionary_without_effect(&self) -> Vec<String> {
        let config = self.config.lock().unwrap();
        crate::dictionary::without_effect(&config.dictionary, config.dictionary_hotwords)
    }

    /// Most recent entries first.
    pub fn history(&self) -> Vec<Entry> {
        self.history.list()
    }

    pub fn clear_history(&self) -> Result<(), String> {
        self.history.clear()
    }

    pub fn copy_text(&self, text: &str) -> Result<(), String> {
        self.copy(text)
    }
}
