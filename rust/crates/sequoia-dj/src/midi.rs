use crate::audio::MixerEngine;
use midir::{Ignore, MidiInput, MidiInputConnection};
use sequoia_core::config::config_dir;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;
use std::sync::mpsc::Sender;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum MidiTarget {
    Crossfader,
    MasterVol,
    CueMix,
    Vol(usize),
    Low(usize),
    Mid(usize),
    High(usize),
    Filter(usize),
    Tempo(usize),
    PlayToggle(usize),
    CueToggle(usize),
    Sync(usize),
    KillLow(usize),
    KillMid(usize),
    KillHigh(usize),
    LoopToggle(usize),
}

impl MidiTarget {
    pub fn all() -> Vec<MidiTarget> {
        use MidiTarget::*;
        vec![
            Crossfader,
            MasterVol,
            CueMix,
            Vol(0),
            Vol(1),
            Low(0),
            Mid(0),
            High(0),
            Filter(0),
            Tempo(0),
            Low(1),
            Mid(1),
            High(1),
            Filter(1),
            Tempo(1),
            PlayToggle(0),
            CueToggle(0),
            Sync(0),
            KillLow(0),
            KillMid(0),
            KillHigh(0),
            LoopToggle(0),
            PlayToggle(1),
            CueToggle(1),
            Sync(1),
            KillLow(1),
            KillMid(1),
            KillHigh(1),
            LoopToggle(1),
        ]
    }

    pub fn label(self) -> &'static str {
        use MidiTarget::*;
        match self {
            Crossfader => "Crossfader",
            MasterVol => "Master Vol",
            CueMix => "Cue/Master Mix",
            Vol(0) => "Deck A Vol",
            Vol(1) => "Deck B Vol",
            Low(0) => "Deck A Low EQ",
            Mid(0) => "Deck A Mid EQ",
            High(0) => "Deck A High EQ",
            Filter(0) => "Deck A Filter",
            Tempo(0) => "Deck A Tempo",
            Low(1) => "Deck B Low EQ",
            Mid(1) => "Deck B Mid EQ",
            High(1) => "Deck B High EQ",
            Filter(1) => "Deck B Filter",
            Tempo(1) => "Deck B Tempo",
            PlayToggle(0) => "Deck A Play/Pause",
            CueToggle(0) => "Deck A Cue PFL",
            Sync(0) => "Deck A Sync",
            KillLow(0) => "Deck A Kill Low",
            KillMid(0) => "Deck A Kill Mid",
            KillHigh(0) => "Deck A Kill High",
            LoopToggle(0) => "Deck A Loop",
            PlayToggle(1) => "Deck B Play/Pause",
            CueToggle(1) => "Deck B Cue PFL",
            Sync(1) => "Deck B Sync",
            KillLow(1) => "Deck B Kill Low",
            KillMid(1) => "Deck B Kill Mid",
            KillHigh(1) => "Deck B Kill High",
            LoopToggle(1) => "Deck B Loop",
            _ => "Unknown",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MidiBinding {
    pub channel: u8,
    pub kind: String, // "cc" | "note"
    pub number: u8,
    pub target: MidiTarget,
}

#[derive(Debug, Clone, Copy)]
pub struct MidiMsg {
    pub channel: u8,
    pub is_note_on: bool,
    pub is_cc: bool,
    pub number: u8,
    pub value: u8,
}

impl MidiMsg {
    pub fn from_raw(bytes: &[u8]) -> Option<Self> {
        if bytes.len() < 3 {
            return None;
        }
        let status = bytes[0] & 0xF0;
        let channel = bytes[0] & 0x0F;
        let number = bytes[1];
        let value = bytes[2];
        match status {
            0xB0 => Some(Self {
                channel,
                is_note_on: false,
                is_cc: true,
                number,
                value,
            }),
            0x90 if value > 0 => Some(Self {
                channel,
                is_note_on: true,
                is_cc: false,
                number,
                value,
            }),
            _ => None,
        }
    }

    pub fn format_short(self) -> String {
        let kind = if self.is_cc { "CC" } else { "Note" };
        format!("Ch{} {} #{} = {}", self.channel + 1, kind, self.number, self.value)
    }
}

fn midi_config_path() -> PathBuf {
    config_dir().join("dj_midi.json")
}

fn default_bindings() -> Vec<MidiBinding> {
    vec![
        MidiBinding { channel: 0, kind: "cc".into(), number: 1, target: MidiTarget::Crossfader },
        MidiBinding { channel: 0, kind: "cc".into(), number: 7, target: MidiTarget::MasterVol },
        MidiBinding { channel: 0, kind: "cc".into(), number: 10, target: MidiTarget::Vol(0) },
        MidiBinding { channel: 0, kind: "cc".into(), number: 11, target: MidiTarget::Vol(1) },
        MidiBinding { channel: 0, kind: "cc".into(), number: 16, target: MidiTarget::Low(0) },
        MidiBinding { channel: 0, kind: "cc".into(), number: 17, target: MidiTarget::Mid(0) },
        MidiBinding { channel: 0, kind: "cc".into(), number: 18, target: MidiTarget::High(0) },
        MidiBinding { channel: 0, kind: "cc".into(), number: 19, target: MidiTarget::Filter(0) },
        MidiBinding { channel: 0, kind: "cc".into(), number: 20, target: MidiTarget::Low(1) },
        MidiBinding { channel: 0, kind: "cc".into(), number: 21, target: MidiTarget::Mid(1) },
        MidiBinding { channel: 0, kind: "cc".into(), number: 22, target: MidiTarget::High(1) },
        MidiBinding { channel: 0, kind: "cc".into(), number: 23, target: MidiTarget::Filter(1) },
    ]
}

pub fn load_bindings() -> Vec<MidiBinding> {
    let p = midi_config_path();
    if let Ok(raw) = fs::read_to_string(&p) {
        if let Ok(parsed) = serde_json::from_str::<Vec<MidiBinding>>(&raw) {
            return parsed;
        }
    }
    default_bindings()
}

pub fn save_bindings(bindings: &[MidiBinding]) {
    let p = midi_config_path();
    if let Some(parent) = p.parent() {
        let _ = fs::create_dir_all(parent);
    }
    if let Ok(json) = serde_json::to_string_pretty(bindings) {
        let _ = fs::write(&p, format!("{}\n", json));
    }
}

pub fn list_ports() -> Vec<String> {
    let Ok(midi_in) = MidiInput::new("sequoia-dj-probe") else {
        return Vec::new();
    };
    midi_in
        .ports()
        .iter()
        .filter_map(|p| midi_in.port_name(p).ok())
        .collect()
}

pub struct MidiManager {
    conn: Option<MidiInputConnection<()>>,
    pub connected_name: Option<String>,
    pub bindings: Vec<MidiBinding>,
    pub last_msg: String,
    pub learn_target: Option<MidiTarget>,
}

impl MidiManager {
    pub fn new() -> Self {
        Self {
            conn: None,
            connected_name: None,
            bindings: load_bindings(),
            last_msg: "Sin mensajes".to_string(),
            learn_target: None,
        }
    }

    pub fn disconnect(&mut self) {
        self.conn.take();
        self.connected_name = None;
    }

    pub fn connect_port(&mut self, index: usize, tx: Sender<MidiMsg>) -> Result<String, String> {
        self.disconnect();
        let mut midi_in = MidiInput::new("sequoia-dj")
            .map_err(|e| format!("Error inicializando MIDI: {}", e))?;
        midi_in.ignore(Ignore::None);
        let ports = midi_in.ports();
        let port = ports
            .get(index)
            .ok_or_else(|| "Puerto MIDI no encontrado".to_string())?;
        let name = midi_in
            .port_name(port)
            .unwrap_or_else(|_| format!("Puerto {}", index));

        let conn = midi_in
            .connect(
                port,
                "sequoia-dj-in",
                move |_stamp, message, _| {
                    if let Some(msg) = MidiMsg::from_raw(message) {
                        let _ = tx.send(msg);
                    }
                },
                (),
            )
            .map_err(|e| format!("No se pudo conectar a {}: {}", name, e))?;

        self.conn = Some(conn);
        self.connected_name = Some(name.clone());
        Ok(name)
    }

    pub fn binding_for(&self, target: MidiTarget) -> Option<&MidiBinding> {
        self.bindings.iter().find(|b| b.target == target)
    }

    pub fn clear_target(&mut self, target: MidiTarget) {
        self.bindings.retain(|b| b.target != target);
        save_bindings(&self.bindings);
    }

    pub fn handle_msg(&mut self, msg: MidiMsg, eng: &mut MixerEngine) -> Option<String> {
        self.last_msg = msg.format_short();

        if let Some(target) = self.learn_target.take() {
            let kind = if msg.is_cc { "cc" } else { "note" }.to_string();
            self.bindings.retain(|b| b.target != target);
            self.bindings.push(MidiBinding {
                channel: msg.channel,
                kind,
                number: msg.number,
                target,
            });
            save_bindings(&self.bindings);
            return Some(format!("MIDI Learn: {} → {}", target.label(), self.last_msg));
        }

        let norm = msg.value as f32 / 127.0;
        let kind_str = if msg.is_cc { "cc" } else { "note" };
        let mut trigger_play = false;

        for b in &self.bindings {
            if b.channel != msg.channel || b.kind != kind_str || b.number != msg.number {
                continue;
            }
            match b.target {
                MidiTarget::Crossfader => eng.crossfader = norm * 2.0 - 1.0,
                MidiTarget::MasterVol => eng.master_vol = norm,
                MidiTarget::CueMix => eng.cue_mix = norm,
                MidiTarget::Vol(d) if d < 2 => eng.decks[d].volume = norm,
                MidiTarget::Low(d) if d < 2 => eng.decks[d].dsp.set_low_db(norm * 36.0 - 24.0),
                MidiTarget::Mid(d) if d < 2 => eng.decks[d].dsp.set_mid_db(norm * 36.0 - 24.0),
                MidiTarget::High(d) if d < 2 => eng.decks[d].dsp.set_high_db(norm * 36.0 - 24.0),
                MidiTarget::Filter(d) if d < 2 => eng.decks[d].dsp.set_filter(norm * 2.0 - 1.0),
                MidiTarget::Tempo(d) if d < 2 => {
                    eng.decks[d].set_tempo(0.84 + norm as f64 * 0.32)
                }
                MidiTarget::PlayToggle(d) if d < 2 && (msg.is_note_on || msg.value >= 64) => {
                    eng.decks[d].toggle_play();
                    if eng.decks[d].playing {
                        trigger_play = true;
                    }
                }
                MidiTarget::CueToggle(d) if d < 2 && (msg.is_note_on || msg.value >= 64) => {
                    eng.decks[d].cue_enabled = !eng.decks[d].cue_enabled;
                }
                MidiTarget::Sync(d) if d < 2 && (msg.is_note_on || msg.value >= 64) => {
                    let other = 1 - d;
                    let target_bpm = eng.decks[other].effective_bpm();
                    eng.decks[d].sync_to_bpm(target_bpm);
                }
                MidiTarget::KillLow(d) if d < 2 && (msg.is_note_on || msg.value >= 64) => {
                    eng.decks[d].dsp.toggle_kill_low();
                }
                MidiTarget::KillMid(d) if d < 2 && (msg.is_note_on || msg.value >= 64) => {
                    eng.decks[d].dsp.toggle_kill_mid();
                }
                MidiTarget::KillHigh(d) if d < 2 && (msg.is_note_on || msg.value >= 64) => {
                    eng.decks[d].dsp.toggle_kill_high();
                }
                MidiTarget::LoopToggle(d) if d < 2 && (msg.is_note_on || msg.value >= 64) => {
                    eng.decks[d].toggle_loop();
                }
                _ => {}
            }
        }
        if trigger_play {
            crate::audio::pause_yt_daemon_if_playing();
        }
        None
    }
}
