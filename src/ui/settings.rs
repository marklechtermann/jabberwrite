//! The settings window.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};
use std::sync::Arc;

use slint::winit_030::winit::event::{ElementState, WindowEvent};
use slint::winit_030::winit::keyboard::{Key as LogicalKey, NamedKey};
use slint::winit_030::winit::monitor::MonitorHandle;
use slint::winit_030::{EventResult, WinitWindowAccessor};
use slint::{ComponentHandle, Model, ModelRc, SharedString, VecModel};

use super::components::{self, DictionaryItem, HistoryItem, SettingsWindow, TestRecording, Topic};
use super::licenses::Licenses;
use super::shortcut::{Outcome, Recorder};
use super::wizard::Wizard;
use crate::app::{App, Purpose};
use crate::dictionary::{edit, Entry};
use crate::{autostart, history, hotkey, permissions, update};

/// Size before the user changes it, in logical pixels; as in ui/settings.slint.
const SIZE: (f64, f64) = (760.0, 560.0);

pub struct Settings {
    app: Arc<App>,
    window: SettingsWindow,
    history: Rc<VecModel<HistoryItem>>,
    licenses: RefCell<Option<Licenses>>,
    /// While a new shortcut is recorded.
    recorder: RefCell<Option<Recorder>>,
    placed: Cell<bool>,
    pub wizard: Rc<Wizard>,
}

impl Settings {
    pub fn new(app: &Arc<App>) -> Result<Rc<Settings>, slint::PlatformError> {
        let window = SettingsWindow::new()?;
        let settings = Rc::new_cyclic(|settings: &Weak<Settings>| Settings {
            app: app.clone(),
            wizard: Wizard::new(app, &window, settings.clone()),
            window,
            history: Rc::default(),
            licenses: RefCell::new(None),
            recorder: RefCell::new(None),
            placed: Cell::new(false),
        });
        settings.connect();
        settings.refresh();
        let global = settings.global();
        if global.get_permissions_missing() {
            global.set_topic(Topic::Permissions);
        }
        Ok(settings)
    }

    fn global(&self) -> components::Settings<'_> {
        self.window.global::<components::Settings>()
    }

    /// Show the window and give it the focus; the first time in the middle of
    /// `monitor`.
    pub fn show(&self, monitor: Option<MonitorHandle>) {
        self.refresh();
        if !self.placed.replace(true) {
            super::center(self.window.window(), monitor.as_ref(), SIZE);
        }
        if let Err(e) = self.window.show() {
            tracing::error!("settings window: {e}");
            return;
        }
        super::to_front(self.window.window());
    }

    /// Nothing may keep listening once the window is gone.
    fn closed(&self) {
        self.stop_test_recording();
        self.cancel_shortcut();
        self.wizard.close();
    }

    /// Read everything that may have changed outside this window.
    fn refresh(&self) {
        let global = self.global();
        let config = self.app.config.lock().unwrap().clone();
        global.set_status(self.app.status().into());
        global.set_config_error(self.app.config_error.clone().unwrap_or_default().into());
        global.set_shortcut(config.shortcut.into());
        global.set_sound_cues(config.sound_cues);
        global.set_show_preview(config.show_preview);
        global.set_copy_to_clipboard(config.copy_to_clipboard);
        global.set_dictionary_hotwords(config.dictionary_hotwords);
        global.set_clear_history_on_exit(config.clear_history_on_exit);
        global.set_autostart(autostart::enabled().unwrap_or(false));
        self.show_dictionary();

        let entries = self.app.history();
        // Only if it changed, which keeps a selection.
        let same = entries.len() == self.history.row_count()
            && entries
                .iter()
                .zip(self.history.iter())
                .all(|(entry, item)| history_item(entry) == item);
        if !same {
            let items: Vec<_> = entries.iter().map(history_item).collect();
            self.history.set_vec(items);
        }

        if let Some(permissions) = permissions::check() {
            global.set_has_permissions(true);
            global.set_microphone_granted(permissions.microphone);
            global.set_input_monitoring_granted(permissions.input_monitoring);
            global.set_accessibility_granted(permissions.accessibility);
        }
        self.set_update(&self.app.update.status());
    }

    fn connect(self: &Rc<Self>) {
        /// A callback that calls a method of `Settings`.
        macro_rules! on {
            ($($callback:ident($($arg:ident),*) => $method:ident;)*) => {$({
                let settings = Rc::downgrade(self);
                self.global().$callback(move |$($arg),*| {
                    // The window lives as long as the settings.
                    let settings = settings.upgrade().expect("settings are gone");
                    settings.$method($($arg),*)
                });
            })*};
        }
        on! {
            on_record_shortcut() => record_shortcut;
            on_cancel_shortcut() => cancel_shortcut;
            on_save_autostart() => save_autostart;
            on_save_sound_cues() => save_sound_cues;
            on_save_show_preview() => save_show_preview;
            on_save_copy_to_clipboard() => save_copy_to_clipboard;
            on_save_dictionary_hotwords() => save_dictionary_hotwords;
            on_save_clear_history_on_exit() => save_clear_history_on_exit;
            on_toggle_test_recording() => toggle_test_recording;
            on_stop_test_recording() => stop_test_recording;
            on_save_entry(original, term, forms) => save_entry;
            on_add_correction(form, term) => add_correction;
            on_remove_entry(term) => remove_entry;
            on_learn(term) => learn;
            on_clear_history() => clear_history;
            on_copy_text(text) => copy_text;
            on_open_permission_settings(kind) => open_permission_settings;
            on_check_update() => check_update;
            on_install_update() => install_update;
            on_load_licenses() => load_licenses;
            on_toggle_license(row) => toggle_license;
            on_open_folder(kind) => open_folder;
            on_open_url(url) => open_url;
        }
        let global = self.global();
        global.on_selected_text(|text, anchor, cursor| selected(&text, anchor, cursor).into());
        global.set_history(self.history.clone().into());
        global.set_version(crate::VERSION.into());
        global.set_repo_url(crate::REPO_URL.into());
        let path = |path: &std::path::Path| SharedString::from(path.display().to_string());
        global.set_config_path(path(&self.app.paths.config));
        global.set_log_path(path(&self.app.paths.logs));
        global.set_history_path(path(&self.app.paths.history));

        let settings = Rc::downgrade(self);
        self.window.window().on_close_requested(move || {
            if let Some(settings) = settings.upgrade() {
                settings.closed();
            }
            slint::CloseRequestResponse::HideWindow
        });
        let settings = Rc::downgrade(self);
        self.window
            .window()
            .on_winit_window_event(move |_, event| match settings.upgrade() {
                Some(settings) => settings.window_event(event),
                None => EventResult::Propagate,
            });
    }

    fn window_event(&self, event: &WindowEvent) -> EventResult {
        match event {
            WindowEvent::Focused(true) => {
                self.refresh();
                EventResult::Propagate
            }
            WindowEvent::KeyboardInput {
                event,
                is_synthetic: false,
                ..
            } => {
                if self.recorder.borrow().is_some() {
                    let outcome = self.recorder.borrow_mut().as_mut().unwrap().event(event);
                    self.shortcut_event(outcome);
                    return EventResult::PreventDefault;
                }
                let escape = event.logical_key == LogicalKey::Named(NamedKey::Escape)
                    && event.state == ElementState::Pressed;
                if escape && self.wizard.is_open() {
                    self.wizard.close();
                    return EventResult::PreventDefault;
                }
                EventResult::Propagate
            }
            _ => EventResult::Propagate,
        }
    }

    fn message(&self, text: impl Into<SharedString>, is_error: bool) {
        self.global().set_message(text.into());
        self.global().set_message_is_error(is_error);
    }

    /// Show an error, or clear the last message.
    fn result(&self, result: Result<(), String>) {
        let is_error = result.is_err();
        self.message(result.err().unwrap_or_default(), is_error);
    }

    pub fn set_status(&self, status: SharedString) {
        self.global().set_status(status);
    }

    // ---- general ----

    fn record_shortcut(&self) {
        // The old shortcut would start a dictation.
        hotkey::set_paused(true);
        *self.recorder.borrow_mut() = Some(Recorder::default());
        self.global().set_shortcut_preview("".into());
        self.global().set_recording_shortcut(true);
    }

    fn cancel_shortcut(&self) {
        if self.recorder.borrow_mut().take().is_some() {
            hotkey::set_paused(false);
            self.global().set_recording_shortcut(false);
        }
    }

    fn shortcut_event(&self, outcome: Outcome) {
        match outcome {
            Outcome::Ignored => {}
            Outcome::Pressed(keys) => self.global().set_shortcut_preview(keys.into()),
            Outcome::Cancelled => self.cancel_shortcut(),
            Outcome::Finished(shortcut) => {
                self.cancel_shortcut();
                match self.app.save_shortcut(&shortcut) {
                    Ok(saved) => {
                        self.message(format!("Shortcut set to {saved}"), false);
                        self.global().set_shortcut(saved.into());
                    }
                    Err(e) => self.message(e, true),
                }
            }
        }
    }

    /// The check box always shows the real state, also after a failure.
    fn save_autostart(&self) {
        self.result(autostart::set(self.global().get_autostart()));
        self.global()
            .set_autostart(autostart::enabled().unwrap_or(false));
    }

    fn save_sound_cues(&self) {
        let enabled = self.global().get_sound_cues();
        let result = self.app.save_sound_cues(enabled);
        self.global().set_sound_cues(enabled == result.is_ok());
        self.result(result);
    }

    fn save_show_preview(&self) {
        let enabled = self.global().get_show_preview();
        let result = self.app.save_show_preview(enabled);
        self.global().set_show_preview(enabled == result.is_ok());
        self.result(result);
    }

    fn save_copy_to_clipboard(&self) {
        let enabled = self.global().get_copy_to_clipboard();
        let result = self.app.save_copy_to_clipboard(enabled);
        self.global()
            .set_copy_to_clipboard(enabled == result.is_ok());
        self.result(result);
    }

    fn save_clear_history_on_exit(&self) {
        let enabled = self.global().get_clear_history_on_exit();
        let result = self.app.save_clear_history_on_exit(enabled);
        self.global()
            .set_clear_history_on_exit(enabled == result.is_ok());
        self.result(result);
    }

    fn save_dictionary_hotwords(&self) {
        let enabled = self.global().get_dictionary_hotwords();
        let result = self.app.save_dictionary_hotwords(enabled);
        self.global()
            .set_dictionary_hotwords(enabled == result.is_ok());
        self.result(result);
        self.show_dictionary();
    }

    fn toggle_test_recording(self: &Rc<Self>) {
        let global = self.global();
        if global.get_test_recording() == TestRecording::Recording {
            self.finish_test_recording(|settings, state, text| {
                settings.global().set_test_text(text.into());
                settings.global().set_test_recording(state);
            });
            return;
        }
        self.app.start(Purpose::Test);
        if self.app.is_recording() {
            global.set_test_recording(TestRecording::Recording);
        } else {
            let text = format!("Cannot record right now. Status: {}", self.app.status());
            global.set_test_text(text.into());
            global.set_test_recording(TestRecording::Failed);
        }
    }

    /// Stop recording; `done` gets the result once the text is recognized.
    fn finish_test_recording(&self, done: fn(&Settings, TestRecording, String)) {
        self.global().set_test_recording(TestRecording::Recognizing);
        let app = self.app.clone();
        std::thread::spawn(move || {
            let result = match app.stop() {
                Some(handle) => handle
                    .join()
                    .unwrap_or_else(|_| Err("recognition panicked".into())),
                None => Ok(None),
            };
            super::with_settings(move |settings| match result {
                Ok(text) => done(settings, TestRecording::Done, text.unwrap_or_default()),
                Err(e) => done(settings, TestRecording::Failed, e),
            });
        });
    }

    fn stop_test_recording(&self) {
        match self.global().get_test_recording() {
            TestRecording::Recording => self.finish_test_recording(|settings, _, _| {
                settings.global().set_test_recording(TestRecording::Idle);
            }),
            TestRecording::Done | TestRecording::Failed => {
                self.global().set_test_recording(TestRecording::Idle);
            }
            TestRecording::Idle | TestRecording::Recognizing => {}
        }
    }

    // ---- dictionary ----

    fn dictionary(&self) -> Vec<Entry> {
        self.app.config.lock().unwrap().dictionary.clone()
    }

    fn show_dictionary(&self) {
        let without_effect = self.app.dictionary_without_effect();
        let items: Vec<_> = self
            .dictionary()
            .iter()
            .map(|entry| DictionaryItem {
                term: entry.term.as_str().into(),
                forms: edit::format_forms(&entry.sounds_like).into(),
                without_effect: without_effect.contains(&entry.term),
            })
            .collect();
        // Replacing the model would close an open editor.
        let current = self.global().get_dictionary();
        if !current.iter().eq(items.iter().cloned()) {
            self.global()
                .set_dictionary(ModelRc::new(VecModel::from(items)));
        }
    }

    pub fn save_dictionary(&self, terms: &[Entry]) -> Result<(), String> {
        let result = self.app.save_dictionary(terms).map(|_| ());
        self.show_dictionary();
        self.result(result.clone());
        result
    }

    fn save_entry(
        &self,
        original: SharedString,
        term: SharedString,
        forms: SharedString,
    ) -> SharedString {
        let original = (!original.is_empty()).then_some(original.as_str());
        let forms = edit::parse_forms(&forms);
        self.save_change(edit::upsert(&self.dictionary(), original, &term, &forms))
    }

    fn add_correction(&self, form: SharedString, term: SharedString) -> SharedString {
        self.save_change(edit::add_correction(&self.dictionary(), &form, &term))
    }

    /// Returns the error message, or an empty string.
    fn save_change(&self, change: Result<Vec<Entry>, String>) -> SharedString {
        change
            .and_then(|terms| self.save_dictionary(&terms))
            .err()
            .unwrap_or_default()
            .into()
    }

    fn remove_entry(&self, term: SharedString) {
        let mut terms = self.dictionary();
        terms.retain(|entry| entry.term != term.as_str());
        let _ = self.save_dictionary(&terms);
    }

    fn learn(&self, term: SharedString) {
        self.wizard.open(&term);
    }

    // ---- history ----

    pub fn add_history(&self, entry: &history::Entry) {
        self.history.insert(0, history_item(entry));
    }

    fn clear_history(&self) {
        let result = self.app.clear_history();
        if result.is_ok() {
            self.history.clear();
        }
        self.result(result);
    }

    fn copy_text(&self, text: SharedString) {
        if let Err(e) = self.app.copy_text(&text) {
            self.message(e, true);
        }
    }

    // ---- other pages ----

    fn open_permission_settings(&self, kind: SharedString) {
        if let Some(url) = permissions::settings_url(&kind) {
            self.open(url);
        }
    }

    pub fn set_update(&self, status: &update::Status) {
        use update::Status;
        let global = self.global();
        let text = match status {
            Status::Idle => String::new(),
            Status::Checking => "Checking for updates…".into(),
            Status::UpToDate => "Jabberwrite is up to date.".into(),
            Status::Available { version } => format!("Version {version} is available."),
            Status::Installing => "Installing the update. Jabberwrite will restart.".into(),
            Status::Error { message } => message.clone(),
        };
        global.set_update_text(text.into());
        global.set_update_failed(matches!(status, Status::Error { .. }));
        global.set_update_busy(matches!(status, Status::Checking | Status::Installing));
        global.set_update_available(matches!(status, Status::Available { .. }));
    }

    fn check_update(&self) {
        let app = self.app.clone();
        std::thread::spawn(move || update::check(&app));
    }

    fn install_update(&self) {
        let app = self.app.clone();
        // A failure is shown as the update status.
        std::thread::spawn(move || update::install(&app));
    }

    fn load_licenses(&self) {
        let mut licenses = self.licenses.borrow_mut();
        let licenses = licenses.get_or_insert_with(Licenses::new);
        self.global().set_licenses(licenses.model());
    }

    fn toggle_license(&self, row: i32) {
        if let Some(licenses) = &mut *self.licenses.borrow_mut() {
            licenses.toggle(row as usize);
        }
    }

    fn open_folder(&self, kind: SharedString) {
        let paths = &self.app.paths;
        let folder = match kind.as_str() {
            "logs" => Some(paths.logs.as_path()),
            "config" => paths.config.parent(),
            _ => paths.history.parent(),
        };
        if let Some(folder) = folder {
            self.open(folder);
        }
    }

    fn open_url(&self, url: SharedString) {
        if url.starts_with("https://") {
            self.open(url.as_str());
        }
    }

    fn open(&self, target: impl AsRef<std::ffi::OsStr>) {
        let target = target.as_ref();
        if let Err(e) = open::that_detached(target) {
            let target = target.to_string_lossy();
            self.message(format!("Cannot open {target}: {e}"), true);
        }
    }
}

fn history_item(entry: &history::Entry) -> HistoryItem {
    let time = chrono::DateTime::parse_from_rfc3339(&entry.time).map_or_else(
        |_| entry.time.clone(),
        |time| {
            time.with_timezone(&chrono::Local)
                .format("%Y-%m-%d %H:%M:%S")
                .to_string()
        },
    );
    HistoryItem {
        time: time.into(),
        text: entry.text.as_str().into(),
    }
}

/// The selected part of `text` on one line; `anchor` and `cursor` are byte
/// offsets in any order.
fn selected(text: &str, anchor: i32, cursor: i32) -> String {
    let range = anchor.min(cursor).max(0) as usize..anchor.max(cursor).max(0) as usize;
    edit::collapse(text.get(range).unwrap_or_default())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selection_works_in_both_directions() {
        let text = "Für  Taury\nund mehr";
        assert_eq!(selected(text, 0, 11), "Für Taury");
        assert_eq!(selected(text, 15, 6), "Taury und");
        assert_eq!(selected(text, 4, 4), "");
        // Not on a character boundary, or outside: nothing rather than a crash.
        assert_eq!(selected(text, 2, 9), "");
        assert_eq!(selected(text, -1, 400), "");
    }

    #[test]
    fn unreadable_times_are_shown_as_they_are() {
        let entry = history::Entry {
            time: "yesterday".into(),
            text: "Hallo".into(),
        };
        assert_eq!(history_item(&entry).time, "yesterday");
    }
}
