//! MIDI foot pedals and controllers: every input port is opened (and ports plugged in later are
//! picked up), and note-ons and control changes are sent to the UI as "midi-input" events. What
//! they do is decided there, where the person binds them.

use serde::Serialize;
use std::collections::HashMap;
use std::time::Duration;
use tauri::{AppHandle, Emitter};

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct MidiEvent {
    /// "note" or "cc"
    kind: &'static str,
    channel: u8,
    number: u8,
    value: u8,
    port: String,
}

pub fn spawn(app: AppHandle) {
    let _ = std::thread::Builder::new().name("midi-in".into()).spawn(move || {
        let mut open: HashMap<String, midir::MidiInputConnection<()>> = HashMap::new();
        loop {
            if let Ok(probe) = midir::MidiInput::new("prisjam-probe") {
                let names: Vec<String> = probe.ports().iter().filter_map(|p| probe.port_name(p).ok()).collect();
                open.retain(|name, _| names.contains(name)); // unplugged: drop the connection
                for name in names {
                    if open.contains_key(&name) {
                        continue;
                    }
                    let Ok(input) = midir::MidiInput::new("prisjam") else { continue };
                    let Some(port) =
                        input.ports().into_iter().find(|p| input.port_name(p).ok().as_deref() == Some(&name))
                    else {
                        continue;
                    };
                    let (app2, port_name) = (app.clone(), name.clone());
                    let conn = input.connect(
                        &port,
                        "prisjam-in",
                        move |_, msg, _| {
                            if msg.len() < 3 {
                                return;
                            }
                            let channel = msg[0] & 0x0f;
                            let kind = match msg[0] & 0xf0 {
                                0x90 if msg[2] > 0 => "note",
                                0xb0 => "cc",
                                _ => return,
                            };
                            let _ = app2.emit(
                                "midi-input",
                                MidiEvent { kind, channel, number: msg[1], value: msg[2], port: port_name.clone() },
                            );
                        },
                        (),
                    );
                    match conn {
                        Ok(c) => {
                            eprintln!("midi: listening to {name}");
                            open.insert(name, c);
                        }
                        Err(e) => eprintln!("midi: could not open {name}: {e}"),
                    }
                }
            }
            std::thread::sleep(Duration::from_secs(2));
        }
    });
}
