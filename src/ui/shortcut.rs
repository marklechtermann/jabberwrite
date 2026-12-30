//! Records a new shortcut from key presses in the settings window.

use slint::winit_030::winit::event::{ElementState, KeyEvent};
use slint::winit_030::winit::keyboard::{
    Key as LogicalKey, KeyCode, NamedKey, PhysicalKey, SmolStr,
};

use crate::keys::Key;

/// What a key event means for the recording.
#[derive(Debug, PartialEq)]
pub enum Outcome {
    /// Keep recording and show these keys.
    Pressed(String),
    Ignored,
    Finished(String),
    Cancelled,
}

/// Keys pressed so far: modifiers plus at most one other key.
#[derive(Default)]
pub struct Recorder {
    modifiers: Vec<Key>,
    key: Option<Key>,
}

const MODIFIERS: [Key; 4] = [Key::Ctrl, Key::Shift, Key::Alt, Key::Super];

impl Recorder {
    pub fn event(&mut self, event: &KeyEvent) -> Outcome {
        self.key_event(
            key(&event.logical_key, event.physical_key),
            event.state == ElementState::Pressed,
        )
    }

    fn key_event(&mut self, key: Option<Key>, pressed: bool) -> Outcome {
        let empty = self.modifiers.is_empty() && self.key.is_none();
        if !pressed {
            // Finish on the first release: macOS swallows releases while Cmd is held.
            return if empty {
                Outcome::Ignored
            } else {
                Outcome::Finished(self.shortcut())
            };
        }
        let Some(key) = key else {
            return Outcome::Ignored;
        };
        if key == Key::Escape && empty {
            return Outcome::Cancelled;
        }
        if !MODIFIERS.contains(&key) {
            self.key = Some(key);
        } else if !self.modifiers.contains(&key) {
            self.modifiers.push(key);
        }
        Outcome::Pressed(self.shortcut())
    }

    fn shortcut(&self) -> String {
        let modifiers = MODIFIERS.iter().filter(|m| self.modifiers.contains(m));
        let keys: Vec<_> = modifiers
            .chain(&self.key)
            .map(|key| key.to_string())
            .collect();
        keys.join("+")
    }
}

/// Modifiers by meaning, other keys by position, as the hooks see them.
fn key(logical: &LogicalKey<SmolStr>, physical: PhysicalKey) -> Option<Key> {
    match logical {
        LogicalKey::Named(NamedKey::Control) => return Some(Key::Ctrl),
        LogicalKey::Named(NamedKey::Shift) => return Some(Key::Shift),
        LogicalKey::Named(NamedKey::Alt) => return Some(Key::Alt),
        LogicalKey::Named(NamedKey::Super | NamedKey::Meta) => return Some(Key::Super),
        _ => {}
    }
    let PhysicalKey::Code(code) = physical else {
        return None;
    };
    Some(match code {
        KeyCode::Space => Key::Space,
        KeyCode::Enter => Key::Enter,
        KeyCode::Tab => Key::Tab,
        KeyCode::Escape => Key::Escape,
        KeyCode::Backspace => Key::Backspace,
        // Named after the W3C codes: "KeyA", "Digit1", "F12".
        code => {
            let name = format!("{code:?}");
            if let Some(name) = name.strip_prefix("Key").or(name.strip_prefix("Digit")) {
                Key::Char(name.chars().next()?)
            } else {
                let n = name.strip_prefix('F')?.parse().ok()?;
                (1..=24).contains(&n).then_some(Key::F(n))?
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn physical(code: KeyCode) -> Option<Key> {
        key(&LogicalKey::Character("x".into()), PhysicalKey::Code(code))
    }

    #[test]
    fn keys_are_named_by_position() {
        assert_eq!(physical(KeyCode::KeyZ), Some(Key::Char('Z')));
        assert_eq!(physical(KeyCode::Digit7), Some(Key::Char('7')));
        assert_eq!(physical(KeyCode::F1), Some(Key::F(1)));
        assert_eq!(physical(KeyCode::F24), Some(Key::F(24)));
        assert_eq!(physical(KeyCode::Space), Some(Key::Space));
        for code in [
            KeyCode::F25,
            KeyCode::Fn,
            KeyCode::Comma,
            KeyCode::ArrowUp,
            KeyCode::Numpad1,
        ] {
            assert_eq!(physical(code), None, "{code:?}");
        }
        let alt_gr = LogicalKey::Named(NamedKey::AltGraph);
        assert_eq!(key(&alt_gr, PhysicalKey::Code(KeyCode::AltRight)), None);
        let left = LogicalKey::Named(NamedKey::Control);
        let code = PhysicalKey::Code(KeyCode::ControlLeft);
        assert_eq!(key(&left, code), Some(Key::Ctrl));
    }

    #[test]
    fn first_release_finishes() {
        let mut recorder = Recorder::default();
        // The release of the click on "Record" with the space bar.
        assert_eq!(
            recorder.key_event(Some(Key::Space), false),
            Outcome::Ignored
        );
        recorder.key_event(Some(Key::Shift), true);
        assert_eq!(
            recorder.key_event(Some(Key::Ctrl), true),
            Outcome::Pressed("Ctrl+Shift".into())
        );
        recorder.key_event(Some(Key::Char('A')), true);
        // Only one key besides the modifiers.
        recorder.key_event(Some(Key::F(5)), true);
        recorder.key_event(Some(Key::F(5)), true);
        recorder.key_event(None, true);
        assert_eq!(
            recorder.key_event(Some(Key::Ctrl), false),
            Outcome::Finished("Ctrl+Shift+F5".into())
        );
    }

    #[test]
    fn escape_alone_cancels() {
        let mut recorder = Recorder::default();
        assert_eq!(
            recorder.key_event(Some(Key::Escape), true),
            Outcome::Cancelled
        );
        recorder.key_event(Some(Key::Ctrl), true);
        assert_eq!(
            recorder.key_event(Some(Key::Escape), true),
            Outcome::Pressed("Ctrl+Escape".into())
        );
    }
}
