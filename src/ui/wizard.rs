//! The dictionary wizard (ADR 0014): type how a word is written, say it five
//! times, review what was recognized. The takes are hands-free: each ends by
//! itself when the speaker pauses, then the next one starts.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};
use std::sync::Arc;
use std::time::Duration;

use slint::{ComponentHandle, ModelRc, SharedString, StyledText, Timer, TimerMode, VecModel};

use super::components::{self, Chip, SettingsWindow, TestResult, WizardStep};
use super::settings::Settings;
use crate::app::{App, Listening, Take};
use crate::dictionary::edit::{self, Variant, VariantStatus};
use crate::dictionary::Entry;
use crate::hotkey;

const TARGET_TAKES: usize = 5;
const FIRST_TAKE_DELAY: Duration = Duration::from_millis(300);
/// Pause between two takes, so the result of the last one can be read.
const TAKE_GAP: Duration = Duration::from_millis(700);
/// Speech is roughly 0.02–0.3 RMS.
const FULL_LEVEL: f32 = 0.25;

pub struct Wizard {
    app: Arc<App>,
    window: slint::Weak<SettingsWindow>,
    settings: Weak<Settings>,
    /// Starts the next take, or the review after the last one.
    next: Timer,
    state: RefCell<State>,
    /// Results of a take that began before the wizard was closed or paused
    /// belong to an older session and are dropped.
    session: Cell<u64>,
}

#[derive(Default)]
struct State {
    /// The entry being trained; `None` for a new word.
    original: Option<String>,
    takes: Vec<String>,
    /// What the review shows; the forms the user edits are in the window.
    variants: Vec<Variant>,
    tests: Vec<Test>,
    /// A review has filled the forms, so a further round only adds to them.
    reviewed: bool,
}

/// A sentence spoken to try the draft.
struct Test {
    /// Without the punctuation around it, as it would be added as a form.
    raw: String,
    text: String,
    hit: bool,
}

impl Wizard {
    pub fn new(app: &Arc<App>, window: &SettingsWindow, settings: Weak<Settings>) -> Rc<Wizard> {
        let wizard = Rc::new(Wizard {
            app: app.clone(),
            window: window.as_weak(),
            settings,
            next: Timer::default(),
            state: RefCell::default(),
            session: Cell::new(0),
        });
        wizard.connect();
        wizard
    }

    fn connect(self: &Rc<Self>) {
        macro_rules! on {
            ($($callback:ident($($arg:ident),*) => $method:ident;)*) => {$({
                let wizard = Rc::downgrade(self);
                self.with(|global| global.$callback(move |$($arg),*| {
                    if let Some(wizard) = wizard.upgrade() {
                        wizard.$method($($arg),*);
                    }
                }));
            })*};
        }
        on! {
            on_term_edited() => update;
            on_forms_edited() => update;
            on_start() => start;
            on_pause() => pause;
            on_resume() => resume;
            on_delete_take(index) => delete_take;
            on_review() => review_now;
            on_toggle_form(form) => toggle_form;
            on_add_form(form) => add_form;
            on_try_it() => try_it;
            on_save() => save;
            on_cancel() => close;
        }
        self.with(|global| global.set_target(TARGET_TAKES as i32));
    }

    fn with<T>(&self, f: impl FnOnce(components::Wizard<'_>) -> T) -> T {
        // The wizard belongs to the settings, which own the window.
        let window = self.window.upgrade().expect("settings window is gone");
        f(window.global::<components::Wizard>())
    }

    pub fn is_open(&self) -> bool {
        self.with(|global| global.get_open())
    }

    /// `term` is an entry to train, or empty for a new word.
    pub fn open(self: &Rc<Self>, term: &str) {
        // The hotkey would start a dictation into this window.
        hotkey::set_paused(true);
        *self.state.borrow_mut() = State {
            original: (!term.is_empty()).then(|| term.to_string()),
            ..State::default()
        };
        self.with(|global| {
            global.set_term(term.into());
            global.set_forms("".into());
            global.set_step(WizardStep::Word);
            global.set_open(true);
        });
        self.say("", "");
        self.update();
        if !term.is_empty() {
            self.speak();
        }
    }

    pub fn close(&self) {
        if !self.is_open() {
            return;
        }
        self.cancel_take();
        hotkey::set_paused(false);
        self.with(|global| global.set_open(false));
    }

    /// Show a hint, an error, or neither.
    fn say(&self, notice: &str, error: &str) {
        self.with(|global| {
            global.set_notice(notice.into());
            global.set_error(error.into());
        });
    }

    fn name(&self) -> String {
        edit::collapse(&self.with(|global| global.get_term()))
    }

    fn forms(&self) -> Vec<String> {
        edit::parse_forms(&self.with(|global| global.get_forms()))
    }

    fn dictionary(&self) -> Vec<Entry> {
        self.app.config.lock().unwrap().dictionary.clone()
    }

    /// The dictionary as it would be saved now.
    fn draft(&self) -> Result<Vec<Entry>, String> {
        let state = self.state.borrow();
        let original = state.original.as_deref();
        edit::upsert(&self.dictionary(), original, &self.name(), &self.forms())
    }

    /// Bring everything that depends on the state or the input up to date.
    fn update(&self) {
        let name = self.name();
        let forms = self.forms();
        let problem = self.draft().err().unwrap_or_default();
        let exists = self.dictionary().iter().any(|e| e.term == name);
        let state = self.state.borrow();
        let takes: Vec<_> = state.takes.iter().map(SharedString::from).collect();
        let chips: Vec<_> = state.variants.iter().map(|v| chip(v, &forms)).collect();
        let tests: Vec<_> = state
            .tests
            .iter()
            .rev()
            .map(|test| TestResult {
                hit: test.hit,
                text: highlight(&test.text, &name),
                raw: test.raw.as_str().into(),
                added: edit::contains_form(&forms, &test.raw),
            })
            .collect();
        let all_correct = !state.variants.is_empty()
            && state
                .variants
                .iter()
                .all(|v| v.status == VariantStatus::Correct);
        self.with(|global| {
            global.set_name(name.into());
            global.set_exists(exists);
            global.set_problem(problem.into());
            global.set_has_forms(!forms.is_empty());
            global.set_takes(ModelRc::new(VecModel::from(takes)));
            global.set_chips(ModelRc::new(VecModel::from(chips)));
            global.set_tests(ModelRc::new(VecModel::from(tests)));
            global.set_all_correct(all_correct);
        });
    }

    // ---- speaking ----

    /// From the first step, or "Record again" from the review.
    fn start(self: &Rc<Self>) {
        let name = self.name();
        if name.is_empty() {
            return;
        }
        if self.with(|global| global.get_step()) == WizardStep::Word {
            let exists = self.dictionary().iter().any(|e| e.term == name);
            self.state.borrow_mut().original = exists.then_some(name);
        }
        self.speak();
    }

    fn speak(self: &Rc<Self>) {
        self.cancel_take();
        self.state.borrow_mut().takes.clear();
        self.say("", "");
        self.with(|global| {
            global.set_paused(false);
            global.set_step(WizardStep::Speak);
        });
        self.update();
        self.idle();
        self.schedule();
    }

    /// Plan the next take, or the review if there are enough.
    fn schedule(self: &Rc<Self>) {
        let takes = self.state.borrow().takes.len();
        let delay = if takes == 0 {
            FIRST_TAKE_DELAY
        } else {
            TAKE_GAP
        };
        let wizard = Rc::downgrade(self);
        self.next.start(TimerMode::SingleShot, delay, move || {
            let Some(wizard) = wizard.upgrade() else {
                return;
            };
            if takes >= TARGET_TAKES {
                wizard.review();
            } else {
                wizard.record(Self::take_done);
            }
        });
    }

    /// Record one take in the background; `done` gets its result.
    fn record(self: &Rc<Self>, done: fn(&Rc<Self>, Result<Take, String>)) {
        self.with(|global| {
            global.set_busy(true);
            global.set_listening_label("Speak now".into());
        });
        let session = self.session.get();
        let app = self.app.clone();
        std::thread::spawn(move || {
            let result = app.take();
            super::with_settings(move |settings| {
                let wizard = &settings.wizard;
                if wizard.session.get() == session {
                    wizard.idle();
                    done(wizard, result);
                }
            });
        });
    }

    fn take_done(self: &Rc<Self>, result: Result<Take, String>) {
        match result {
            Ok(Take::Text(text)) if !edit::clean_take(&text).is_empty() => {
                let text = edit::clean_take(&text).to_string();
                self.state.borrow_mut().takes.push(text);
                self.say("", "");
                self.update();
            }
            Ok(Take::Text(_) | Take::Empty) => self.say("Nothing recognized. Say it again.", ""),
            Ok(Take::NoSpeech) => {
                self.set_paused();
                self.say(
                    "Didn't hear anything. Click Continue when you are ready.",
                    "",
                );
                return;
            }
            Ok(Take::Cancelled) => {}
            Err(e) => {
                self.set_paused();
                self.say("", &e);
                return;
            }
        }
        self.idle();
        self.schedule();
    }

    pub fn take_progress(&self, state: Listening, level: f32) {
        self.with(|global| {
            // Progress of a take that has been cancelled.
            if !global.get_busy() {
                return;
            }
            let label = match state {
                Listening::Waiting => "Speak now",
                Listening::Speaking => "Listening…",
                Listening::Recognizing => "Recognizing…",
            };
            global.set_listening_label(label.into());
            global.set_speaking(state == Listening::Speaking);
            // The square root spreads speech over the bar.
            global.set_level((level / FULL_LEVEL).sqrt().min(1.0));
        });
    }

    /// Nothing is being recorded or recognized.
    fn idle(&self) {
        let done = self.state.borrow().takes.len() >= TARGET_TAKES;
        self.with(|global| {
            global.set_busy(false);
            global.set_speaking(false);
            global.set_level(0.0);
            let label = if global.get_paused() {
                "Paused"
            } else if done {
                "Done"
            } else {
                "Get ready…"
            };
            global.set_listening_label(label.into());
        });
    }

    /// Stop listening, and make sure nothing starts again by itself.
    fn cancel_take(&self) {
        self.session.set(self.session.get() + 1);
        self.next.stop();
        self.app.cancel_take();
        self.idle();
    }

    fn set_paused(&self) {
        self.with(|global| global.set_paused(true));
        self.idle();
    }

    fn pause(&self) {
        self.cancel_take();
        self.set_paused();
    }

    fn resume(self: &Rc<Self>) {
        self.with(|global| global.set_paused(false));
        self.say("", "");
        self.idle();
        self.schedule();
    }

    fn delete_take(self: &Rc<Self>, index: i32) {
        self.state.borrow_mut().takes.remove(index as usize);
        self.update();
        let waiting = self.with(|global| !global.get_paused() && !global.get_busy());
        if waiting {
            // The review may have been next.
            self.idle();
            self.schedule();
        }
    }

    // ---- review ----

    fn review_now(self: &Rc<Self>) {
        self.cancel_take();
        self.review();
    }

    fn review(&self) {
        let name = self.name();
        let dictionary = self.dictionary();
        {
            let mut state = self.state.borrow_mut();
            let original = state.original.as_deref();
            let variants = edit::group_takes(&state.takes, &name, &dictionary, original);
            // Keep what was already there, from the entry or an earlier round.
            let forms = if state.reviewed {
                self.forms()
            } else {
                dictionary
                    .iter()
                    .find(|e| Some(e.term.as_str()) == original)
                    .map(|e| e.sounds_like.clone())
                    .unwrap_or_default()
            };
            let new = variants
                .iter()
                .filter(|v| v.status == VariantStatus::New)
                .map(|v| &v.text);
            self.set_forms(&edit::add_forms(&forms, new));
            state.variants = variants;
            state.tests.clear();
            state.reviewed = true;
        }
        self.say("", "");
        self.with(|global| {
            global.set_paused(false);
            global.set_step(WizardStep::Review);
        });
        self.idle();
        self.update();
    }

    fn set_forms(&self, forms: &[String]) {
        self.with(|global| global.set_forms(edit::format_forms(forms).into()));
    }

    fn toggle_form(&self, form: SharedString) {
        let mut forms = self.forms();
        if edit::contains_form(&forms, &form) {
            let key = edit::variant_key(&form);
            forms.retain(|f| edit::variant_key(f) != key);
        } else {
            forms = edit::add_forms(&forms, [&form]);
        }
        self.set_forms(&forms);
        self.update();
    }

    fn add_form(&self, form: SharedString) {
        self.set_forms(&edit::add_forms(&self.forms(), [&form]));
        self.update();
    }

    fn try_it(self: &Rc<Self>) {
        self.say("", "");
        self.record(Self::test_done);
    }

    fn test_done(self: &Rc<Self>, result: Result<Take, String>) {
        match result {
            Ok(Take::Text(raw)) => {
                let Ok(draft) = self.draft() else { return };
                let text = crate::dictionary::apply(&raw, &draft);
                let hit = text.contains(&self.name());
                let raw = edit::clean_take(&raw).to_string();
                self.state.borrow_mut().tests.push(Test { raw, text, hit });
                self.update();
            }
            Ok(Take::Empty) => self.say("Nothing recognized.", ""),
            Ok(Take::NoSpeech) => self.say("Didn't hear anything.", ""),
            Ok(Take::Cancelled) => {}
            Err(e) => self.say("", &e),
        }
    }

    fn save(&self) {
        let saved = self.draft().and_then(|draft| {
            let settings = self.settings.upgrade().ok_or("The settings are closed.")?;
            settings.save_dictionary(&draft)
        });
        match saved {
            Ok(()) => self.close(),
            Err(e) => self.say("", &e),
        }
    }
}

fn chip(variant: &Variant, forms: &[String]) -> Chip {
    let note = match &variant.status {
        VariantStatus::Correct => "already correct".to_string(),
        VariantStatus::Conflict { owner } => format!("belongs to {owner}"),
        VariantStatus::New | VariantStatus::Short => String::new(),
    };
    Chip {
        text: variant.text.as_str().into(),
        count: variant.count as i32,
        locked: !note.is_empty(),
        note: note.into(),
        included: edit::contains_form(forms, &variant.text),
    }
}

/// `text` with every occurrence of `term` in bold.
fn highlight(text: &str, term: &str) -> StyledText {
    let escaped = escape_markdown(text);
    let markdown = if term.is_empty() {
        escaped
    } else {
        let term = escape_markdown(term);
        escaped.replace(&term, &format!("**{term}**"))
    };
    StyledText::from_markdown(&markdown).unwrap_or_else(|_| StyledText::from_plain_text(text))
}

fn escape_markdown(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if c.is_ascii_punctuation() {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn highlighted_text_is_taken_literally() {
        assert_eq!(escape_markdown("a_b *c* <d>"), r"a\_b \*c\* \<d\>");
        let bold = StyledText::from_markdown(r"use **node\.js** now").unwrap();
        assert!(highlight("use node.js now", "node.js") == bold);
        let plain = StyledText::from_markdown("no match").unwrap();
        assert!(highlight("no match", "node.js") == plain);
    }

    #[test]
    fn chips_explain_why_they_are_locked() {
        let variant = |status| Variant {
            text: "Engine X".into(),
            count: 2,
            status,
        };
        let forms = ["engine x".to_string()];
        let new = chip(&variant(VariantStatus::New), &forms);
        assert!(new.included && !new.locked);
        let owner = "nginx".to_string();
        let taken = chip(&variant(VariantStatus::Conflict { owner }), &[]);
        assert!(!taken.included && taken.locked);
        assert_eq!(taken.note, "belongs to nginx");
    }
}
