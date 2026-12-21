//! Keyboard bindings, shortcut capture and parsing.
use super::*;

impl App {
    pub(super) fn handle_hotkeys(&mut self, ctx: &egui::Context) {
        let captured = ctx.input(|i| {
            i.events.iter().find_map(|e| match e {
                egui::Event::Key {
                    key,
                    pressed: true,
                    modifiers,
                    ..
                } => {
                    if is_modifier_key(*key) {
                        None
                    } else {
                        Some((*key, *modifiers))
                    }
                }
                _ => None,
            })
        });
        if self.hotkey_capture {
            if let Some((key, modifiers)) = captured {
                if key == egui::Key::Escape {
                    self.hotkey_capture = false;
                } else {
                    self.settings.restart_hotkey = format_hotkey(key, modifiers);
                    self.settings_dirty = true;
                    self.hotkey_capture = false;
                }
            }
            return;
        }
        if let Some((key, ctrl, shift, alt)) = parse_hotkey(&self.settings.restart_hotkey) {
            let pressed = ctx.input(|i| {
                i.events.iter().any(|e| {
                    matches!(
                        e,
                        egui::Event::Key {
                            key: k,
                            pressed: true,
                            modifiers,
                            ..
                        } if *k == key
                            && modifiers.ctrl == ctrl
                            && modifiers.shift == shift
                            && modifiers.alt == alt
                    )
                })
            });
            if pressed && self.settings.restart_enabled {
                self.restart_app();
            }
        }
        let player_keys_allowed = self.panel_draft.is_none()
            && !self.settings_open
            && !self.login.open
            && !self.net_check_open
            && !self.queue_open
            && !ctx.text_edit_focused();
        if player_keys_allowed && self.settings.space_enabled {
            let space = ctx.input(|i| {
                i.events.iter().any(|e| {
                    matches!(
                        e,
                        egui::Event::Key {
                            key: egui::Key::Space,
                            pressed: true,
                            repeat: false,
                            modifiers,
                            ..
                        } if !modifiers.ctrl
                            && !modifiers.shift
                            && !modifiers.alt
                            && !modifiers.command
                            && !modifiers.mac_cmd
                    )
                })
            });
            if space {
                ctx.input_mut(|i| {
                    i.events.retain(|e| {
                        !matches!(
                            e,
                            egui::Event::Key {
                                key: egui::Key::Space,
                                pressed: true,
                                ..
                            }
                        )
                    });
                });
                self.toggle_play();
            }
        }
    }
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
