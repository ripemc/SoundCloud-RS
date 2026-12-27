//! Keyboard bindings, shortcut capture and parsing.
use super::*;

#[derive(Default)]
pub(super) struct Draft {
    pub bindings: [String; 2],
    pub enabled: [bool; 2],
    pub search: String,
    pub capture: Option<usize>,
    pub find_key: bool,
}
impl Draft {
    pub(super) fn conflict(&self) -> bool {
        self.enabled.iter().all(|b| *b)
            && parse_hotkey(&self.bindings[0]) == parse_hotkey(&self.bindings[1])
    }
}
impl App {
    pub(super) fn open_keys(&mut self) {
        self.settings_open = true;
        self.hotkey_draft = Some(Draft {
            bindings: [
                self.settings.space_hotkey.clone(),
                self.settings.restart_hotkey.clone(),
            ],
            enabled: [self.settings.space_enabled, self.settings.restart_enabled],
            ..Default::default()
        });
    }

    pub(super) fn handle_hotkeys(&mut self, ctx: &egui::Context) {
        let Some((key, m)) = ctx.input(|i| {
            i.events.iter().find_map(|e| match e {
                egui::Event::Key {
                    key,
                    pressed: true,
                    repeat: false,
                    modifiers,
                    ..
                } if !is_modifier_key(*key) => Some((*key, *modifiers)),
                _ => None,
            })
        }) else {
            return;
        };
        if let Some(d) = &mut self.hotkey_draft {
            if d.capture.is_some() || d.find_key {
                if key != egui::Key::Escape {
                    let combo = format_hotkey(key, m);
                    if parse_hotkey(&combo).is_none() {
                        return;
                    }
                    if let Some(i) = d.capture {
                        d.bindings[i] = combo;
                    } else {
                        d.search = combo;
                    }
                }
                d.capture = None;
                d.find_key = false;
                ctx.input_mut(|i| {
                    i.events
                        .retain(|e| !matches!(e,egui::Event::Key{key:k,..} if *k==key))
                });
            }
            return;
        }
        if self.panel_draft.is_some()
            || self.settings_open
            || self.login.open
            || self.net_check_open
            || self.queue_open
            || self.now.show
            || self.now.zoom.is_some()
            || self.editor.is_some()
            || ctx.text_edit_focused()
        {
            return;
        }
        let chord = Some((key, m.ctrl, m.shift, m.alt));
        if self.settings.restart_enabled && chord == parse_hotkey(&self.settings.restart_hotkey) {
            self.restart_app();
        } else if self.settings.space_enabled && chord == parse_hotkey(&self.settings.space_hotkey)
        {
            ctx.input_mut(|i| {
                i.events
                    .retain(|e| !matches!(e,egui::Event::Key{key:k,pressed:true,..} if *k==key))
            });
            self.toggle_play();
        }
    }
}
#[test]
fn draft_duplicate_binding() {
    let mut d = Draft {
        bindings: ["Ctrl+R".into(), "Control+R".into()],
        enabled: [true, true],
        ..Default::default()
    };
    assert!(d.conflict());
    d.enabled[1] = false;
    assert!(!d.conflict());
    assert_eq!(
        parse_hotkey("Space"),
        Some((egui::Key::Space, false, false, false))
    );
}
fn parse_hotkey(text: &str) -> Option<(egui::Key, bool, bool, bool)> {
    let mut ctrl = false;
    let mut shift = false;
    let mut alt = false;
    let mut key = None;
    for part in text.split('+') {
        let part = part.trim();
        if part.is_empty() {
            continue;
        }
        match part.to_ascii_lowercase().as_str() {
            "ctrl" | "control" => ctrl = true,
            "shift" => shift = true,
            "alt" => alt = true,
            _ => {
                if let Some(k) = egui::Key::from_name(part) {
                    key = Some(k);
                }
            }
        }
    }
    key.map(|k| (k, ctrl, shift, alt))
}

fn format_hotkey(key: egui::Key, modifiers: egui::Modifiers) -> String {
    let mut parts = Vec::new();
    if modifiers.ctrl || modifiers.command {
        parts.push("Ctrl".to_string());
    }
    if modifiers.alt {
        parts.push("Alt".to_string());
    }
    if modifiers.shift {
        parts.push("Shift".to_string());
    }
    parts.push(key.name().to_string());
    parts.join("+")
}

fn is_modifier_key(key: egui::Key) -> bool {
    matches!(
        key,
        egui::Key::ShiftLeft
            | egui::Key::ShiftRight
            | egui::Key::ControlLeft
            | egui::Key::ControlRight
            | egui::Key::AltLeft
            | egui::Key::AltRight
            | egui::Key::SuperLeft
            | egui::Key::SuperRight
    )
}

#[cfg(test)]
mod hotkey_tests {
    use super::{format_hotkey, is_modifier_key, parse_hotkey};
    use egui::{Key, Modifiers};

    #[test]
    fn parses_ctrl_r() {
        assert_eq!(parse_hotkey("Ctrl+R"), Some((Key::R, true, false, false)));
    }

    #[test]
    fn accepts_extra_spaces_and_order() {
        assert_eq!(
            parse_hotkey(" Alt + Ctrl + F5 "),
            Some((Key::F5, true, false, true))
        );
    }

    #[test]
    fn rejects_incomplete_combo() {
        assert!(parse_hotkey("").is_none());
        assert!(parse_hotkey("Ctrl+Shift").is_none());
    }

    #[test]
    fn formats_capture_in_order() {
        let mods = Modifiers {
            ctrl: true,
            alt: true,
            shift: true,
            ..Default::default()
        };
        assert_eq!(format_hotkey(Key::R, mods), "Ctrl+Alt+Shift+R");
    }

    #[test]
    fn modifier_keys_are_skipped_while_capturing() {
        assert!(is_modifier_key(Key::ControlLeft));
        assert!(!is_modifier_key(Key::R));
    }
}
