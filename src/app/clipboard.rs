//! Clipboard integration for the egui input and output passes.
use super::*;

impl App {
    pub(super) fn clipboard_input(&self, ctx: &egui::Context) {
        let (cmd, paste, copy, cut) = ctx.input(|i| {
            (
                i.modifiers.command,
                i.focused && paste_pressed(&i.events),
                i.key_pressed(egui::Key::C),
                i.key_pressed(egui::Key::X),
            )
        });
        if !cmd {
            return;
        }
        let (has_paste, has_copy, has_cut) = ctx.input(|i| {
            let mut p = false;
            let mut c = false;
            let mut x = false;
            for e in &i.events {
                match e {
                    egui::Event::Paste(_) => p = true,
                    egui::Event::Copy => c = true,
                    egui::Event::Cut => x = true,
                    _ => {}
                }
            }
            (p, c, x)
        });
        if paste && !has_paste {
            if let Some(text) = crate::clipboard::get_text() {
                ctx.input_mut(|i| i.events.push(egui::Event::Paste(text)));
            }
        }
        if copy && !has_copy {
            ctx.input_mut(|i| i.events.push(egui::Event::Copy));
        }
        if cut && !has_cut {
            ctx.input_mut(|i| i.events.push(egui::Event::Cut));
        }
    }

    pub(super) fn clipboard_output(&self, ctx: &egui::Context) {
        let copies: Vec<String> = ctx.output_mut(|out| {
            let mut texts = Vec::new();
            out.commands.retain(|cmd| match cmd {
                egui::OutputCommand::CopyText(text) => {
                    texts.push(text.clone());
                    false
                }
                _ => true,
            });
            texts
        });
        for text in copies {
            crate::clipboard::set_text(&text);
        }
    }
}

fn paste_pressed(events: &[egui::Event]) -> bool {
    events.iter().any(|e|matches!(e,egui::Event::Key{key:egui::Key::V,pressed:true,repeat:false,modifiers,..} if modifiers.command))
}
#[test]
fn paste_needs_a_fresh_chord() {
    let key = |command, repeat| egui::Event::Key {
        key: egui::Key::V,
        physical_key: None,
        pressed: true,
        repeat,
        modifiers: egui::Modifiers {
            command,
            ..Default::default()
        },
    };
    assert!(!paste_pressed(&[]));
    assert!(!paste_pressed(&[key(false, false), key(true, true)]));
    assert!(paste_pressed(&[key(true, false)]));
}
