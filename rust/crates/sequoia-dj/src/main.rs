mod analysis;
mod audio;
mod deck;
mod dsp;
mod library;
mod midi;
mod ui;

use audio::{pause_yt_daemon_if_playing, AudioSystem, CueOutputMode};
use crossterm::event::{
    self, DisableMouseCapture, EnableMouseCapture, Event, KeyCode, KeyEvent, KeyEventKind,
    KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};
use crossterm::execute;
use crossterm::terminal::{
    disable_raw_mode, enable_raw_mode, EnterAlternateScreen, LeaveAlternateScreen,
};
use library::{
    fetch_yt_queue, load_item_async, load_path_async, scan_local_music, search_youtube, BrowserTab,
    LibraryItem, LoadResult,
};
use midi::{MidiManager, MidiMsg, MidiTarget};
use ratatui::backend::CrosstermBackend;
use ratatui::layout::Rect;
use ratatui::Terminal;
use serde_json::json;
use std::io;
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use std::time::{Duration, Instant};
use ui::{ClickAction, DeckSnapshot, DjPalette, HitBox};

pub struct App {
    pub active_deck: usize,
    pub browser_tab: BrowserTab,
    pub browser_index: usize,
    pub local_items: Vec<LibraryItem>,
    pub yt_results: Vec<LibraryItem>,
    pub yt_queue: Vec<LibraryItem>,
    pub yt_searching: bool,
    pub search_input: String,
    pub show_search: bool,
    pub show_audio_modal: bool,
    pub show_midi_modal: bool,
    pub show_help: bool,
    pub audio_devices: Vec<String>,
    pub master_device_idx: Option<usize>,
    pub cue_device_idx: Option<usize>,
    pub audio_modal_row: usize,
    pub cue_mode: CueOutputMode,
    pub cue_mix: f32,
    pub cue_vol: f32,
    pub active_master_name: String,
    pub active_cue_name: String,
    pub midi_ports: Vec<String>,
    pub midi_target_idx: usize,
    pub midi: MidiManager,
    pub status_msg: Option<String>,
    pub status_until: Option<Instant>,
    pub should_quit: bool,
    pub snap_a: DeckSnapshot,
    pub snap_b: DeckSnapshot,
    pub crossfader: f32,
    pub master_vol: f32,
    pub master_vu_l: f32,
    pub master_vu_r: f32,
    pub master_bands: [f32; 12],
    pub udp_active: bool,
    pub palette: DjPalette,
    hit_boxes: Vec<HitBox>,
    browser_area: Rect,
    active_drag: Option<(ClickAction, Rect)>,
    last_browser_click: Option<(usize, Instant)>,
    load_tx: Sender<LoadResult>,
    load_rx: Receiver<LoadResult>,
    search_tx: Sender<Result<Vec<LibraryItem>, String>>,
    search_rx: Receiver<Result<Vec<LibraryItem>, String>>,
    midi_tx: Sender<MidiMsg>,
    midi_rx: Receiver<MidiMsg>,
}

impl App {
    fn new(audio: &AudioSystem) -> Self {
        let (load_tx, load_rx) = mpsc::channel();
        let (search_tx, search_rx) = mpsc::channel();
        let (midi_tx, midi_rx) = mpsc::channel();

        let local_items = scan_local_music();
        let (yt_queue, yt_results) = fetch_yt_queue();
        let audio_devices = audio::list_output_devices();
        let master_device_idx = audio_devices
            .iter()
            .position(|d| d == &audio.active_master_name);
        let midi_ports = midi::list_ports();
        let mut midi = MidiManager::new();
        if !midi_ports.is_empty() {
            let _ = midi.connect_port(0, midi_tx.clone());
        }

        let empty_snap = DeckSnapshot {
            title: "Sin pista cargada".into(),
            artist: "Pulsa a/b en la lista inferior".into(),
            source: "local".into(),
            loading_label: None,
            has_track: false,
            playing: false,
            playhead_sec: 0.0,
            duration_sec: 0.0,
            base_bpm: 120.0,
            effective_bpm: 120.0,
            first_beat_sec: 0.0,
            tempo: 1.0,
            volume: 0.85,
            cue_enabled: false,
            hot_cues_sec: [None; 4],
            loop_active: false,
            loop_beats: 4.0,
            loop_start_sec: 0.0,
            loop_end_sec: 0.0,
            low_db: 0.0,
            mid_db: 0.0,
            high_db: 0.0,
            kill_low: false,
            kill_mid: false,
            kill_high: false,
            filter: 0.0,
            vu_l: 0.0,
            vu_r: 0.0,
            waveform: Vec::new(),
        };

        Self {
            active_deck: 0,
            browser_tab: BrowserTab::Local,
            browser_index: 0,
            local_items,
            yt_results,
            yt_queue,
            yt_searching: false,
            search_input: String::new(),
            show_search: false,
            show_audio_modal: false,
            show_midi_modal: false,
            show_help: false,
            audio_devices,
            master_device_idx,
            cue_device_idx: None,
            audio_modal_row: 0,
            cue_mode: CueOutputMode::Off,
            cue_mix: 0.0,
            cue_vol: 0.85,
            active_master_name: audio.active_master_name.clone(),
            active_cue_name: audio.active_cue_name.clone(),
            midi_ports,
            midi_target_idx: 0,
            midi,
            status_msg: None,
            status_until: None,
            should_quit: false,
            snap_a: empty_snap.clone(),
            snap_b: empty_snap,
            crossfader: 0.0,
            master_vol: 0.85,
            master_vu_l: 0.0,
            master_vu_r: 0.0,
            master_bands: [0.0; 12],
            udp_active: false,
            palette: DjPalette::from_sequoia_theme(),
            hit_boxes: Vec::new(),
            browser_area: Rect::default(),
            active_drag: None,
            last_browser_click: None,
            load_tx,
            load_rx,
            search_tx,
            search_rx,
            midi_tx,
            midi_rx,
        }
    }

    pub fn set_status(&mut self, msg: impl Into<String>) {
        self.status_msg = Some(msg.into());
        self.status_until = Some(Instant::now() + Duration::from_secs(4));
    }

    pub fn current_browser_items(&self) -> &[LibraryItem] {
        match self.browser_tab {
            BrowserTab::Local => &self.local_items,
            BrowserTab::YouTube => &self.yt_results,
            BrowserTab::Queue => &self.yt_queue,
        }
    }

    fn sync_snapshots(&mut self, audio: &AudioSystem) {
        let eng = audio.engine.lock().unwrap();
        let make_snap = |d: &deck::DeckState| -> DeckSnapshot {
            let sr = d
                .track
                .as_ref()
                .map(|t| t.sample_rate as f64)
                .unwrap_or(48000.0);
            DeckSnapshot {
                title: d
                    .track
                    .as_ref()
                    .map(|t| t.title.clone())
                    .unwrap_or_else(|| "Sin pista cargada".into()),
                artist: d
                    .track
                    .as_ref()
                    .map(|t| t.artist.clone())
                    .unwrap_or_else(|| "Pulsa a/b/Enter abajo".into()),
                source: d
                    .track
                    .as_ref()
                    .map(|t| t.source.clone())
                    .unwrap_or_else(|| "local".into()),
                loading_label: d.loading_label.clone(),
                has_track: d.track.is_some(),
                playing: d.playing,
                playhead_sec: d.playhead_sec(),
                duration_sec: d.duration_sec(),
                base_bpm: d.base_bpm(),
                effective_bpm: d.effective_bpm(),
                first_beat_sec: d.track.as_ref().map(|t| t.first_beat_sec).unwrap_or(0.0),
                tempo: d.tempo,
                volume: d.volume,
                cue_enabled: d.cue_enabled,
                hot_cues_sec: d.hot_cues.map(|c| c.map(|f| f / sr)),
                loop_active: d.loop_active,
                loop_beats: d.loop_beats,
                loop_start_sec: d.loop_start / sr,
                loop_end_sec: d.loop_end / sr,
                low_db: d.dsp.low_db,
                mid_db: d.dsp.mid_db,
                high_db: d.dsp.high_db,
                kill_low: d.dsp.kill_low,
                kill_mid: d.dsp.kill_mid,
                kill_high: d.dsp.kill_high,
                filter: d.dsp.filter,
                vu_l: d.vu_l,
                vu_r: d.vu_r,
                waveform: d
                    .track
                    .as_ref()
                    .map(|t| t.waveform.clone())
                    .unwrap_or_default(),
            }
        };
        self.snap_a = make_snap(&eng.decks[0]);
        self.snap_b = make_snap(&eng.decks[1]);
        self.crossfader = eng.crossfader;
        self.master_vol = eng.master_vol;
        self.master_vu_l = eng.master_vu_l;
        self.master_vu_r = eng.master_vu_r;
        self.master_bands = eng.master_bands;
        self.cue_mode = eng.cue_mode;
        self.cue_mix = eng.cue_mix;
        self.cue_vol = eng.cue_vol;
        drop(eng);
        self.active_master_name = audio.active_master_name.clone();
        self.active_cue_name = audio.active_cue_name.clone();
        self.udp_active = audio.udp_active.load(Ordering::Relaxed);
    }

    fn load_index_into(&mut self, row_idx: usize, deck_idx: usize, audio: &AudioSystem) {
        let items = self.current_browser_items();
        let Some(item) = items.get(row_idx).cloned() else {
            return;
        };
        {
            let mut eng = audio.engine.lock().unwrap();
            eng.decks[deck_idx].loading_label = Some(item.title.clone());
        }
        self.set_status(format!(
            "Cargando '{}' en Deck {}…",
            item.title,
            if deck_idx == 0 { 'A' } else { 'B' }
        ));
        load_item_async(deck_idx, item, self.load_tx.clone());
    }

    fn load_selected_into(&mut self, deck_idx: usize, audio: &AudioSystem) {
        self.load_index_into(self.browser_index, deck_idx, audio);
    }
}

fn apply_drag_action(audio: &AudioSystem, action: ClickAction, frac: f32) {
    let mut eng = audio.engine.lock().unwrap();
    match action {
        ClickAction::CrossfaderBar => eng.crossfader = frac * 2.0 - 1.0,
        ClickAction::DeckVolBar(d) if d < 2 => eng.decks[d].volume = frac,
        ClickAction::MasterVolBar => eng.master_vol = frac,
        ClickAction::FilterBar(d) if d < 2 => {
            let v = frac * 2.0 - 1.0;
            eng.decks[d].dsp.set_filter(if v.abs() < 0.04 { 0.0 } else { v });
        }
        ClickAction::SeekOverview(d) if d < 2 => {
            let dur = eng.decks[d].duration_sec();
            if dur > 0.0 {
                let target_sec = frac as f64 * dur;
                let cur = eng.decks[d].playhead_sec();
                eng.decks[d].seek_seconds(target_sec - cur);
            }
        }
        _ => {}
    }
}

fn apply_click_action(app: &mut App, audio: &mut AudioSystem, hb: HitBox) {
    let action = hb.action;
    match action {
        ClickAction::Noop => {}
        ClickAction::CloseModal => {
            app.midi.learn_target = None;
            app.show_search = false;
            app.show_audio_modal = false;
            app.show_midi_modal = false;
            app.show_help = false;
        }
        ClickAction::OpenAudioModal => {
            app.audio_devices = audio::list_output_devices();
            app.show_audio_modal = true;
        }
        ClickAction::OpenMidiModal => {
            app.midi_ports = midi::list_ports();
            app.show_midi_modal = true;
        }
        ClickAction::OpenSearchModal => {
            app.search_input.clear();
            app.show_search = true;
        }
        ClickAction::OpenHelpModal => app.show_help = true,
        ClickAction::RefreshLibrary => {
            app.palette = DjPalette::from_sequoia_theme();
            app.local_items = scan_local_music();
            let (q, r) = fetch_yt_queue();
            app.yt_queue = q;
            if !r.is_empty() {
                app.yt_results = r;
            }
            app.set_status("Biblioteca ~/Music, cola y tema actualizados.");
        }
        ClickAction::Quit => app.should_quit = true,
        ClickAction::FocusDeck(d) if d < 2 => app.active_deck = d,
        ClickAction::TogglePlay(d) if d < 2 => {
            app.active_deck = d;
            let mut eng = audio.engine.lock().unwrap();
            eng.decks[d].toggle_play();
            let playing = eng.decks[d].playing;
            drop(eng);
            if playing {
                pause_yt_daemon_if_playing();
            }
        }
        ClickAction::ToggleCue(d) if d < 2 => {
            app.active_deck = d;
            let mut eng = audio.engine.lock().unwrap();
            eng.decks[d].cue_enabled = !eng.decks[d].cue_enabled;
        }
        ClickAction::SyncDeck(d) if d < 2 => {
            app.active_deck = d;
            let mut eng = audio.engine.lock().unwrap();
            let target = eng.decks[1 - d].effective_bpm();
            eng.decks[d].sync_to_bpm(target);
            app.set_status(format!(
                "Deck {} sincronizado a {:.1} BPM",
                if d == 0 { 'A' } else { 'B' },
                eng.decks[d].effective_bpm()
            ));
        }
        ClickAction::ToggleLoop(d) if d < 2 => {
            app.active_deck = d;
            audio.engine.lock().unwrap().decks[d].toggle_loop();
        }
        ClickAction::HalveLoop(d) if d < 2 => {
            app.active_deck = d;
            audio.engine.lock().unwrap().decks[d].halve_loop();
        }
        ClickAction::DoubleLoop(d) if d < 2 => {
            app.active_deck = d;
            audio.engine.lock().unwrap().decks[d].double_loop();
        }
        ClickAction::HotCue(d, slot) if d < 2 => {
            app.active_deck = d;
            audio.engine.lock().unwrap().decks[d].trigger_hot_cue(slot);
        }
        ClickAction::ClearHotCues(d) if d < 2 => {
            app.active_deck = d;
            let mut eng = audio.engine.lock().unwrap();
            for s in 0..4 {
                eng.decks[d].clear_hot_cue(s);
            }
            app.set_status(format!("Hot Cues Deck {} borrados.", if d == 0 { 'A' } else { 'B' }));
        }
        ClickAction::TempoStep(d, dir) if d < 2 => {
            app.active_deck = d;
            audio.engine.lock().unwrap().decks[d].adjust_tempo(dir as f64 * 0.005);
        }
        ClickAction::TempoReset(d) if d < 2 => {
            app.active_deck = d;
            audio.engine.lock().unwrap().decks[d].set_tempo(1.0);
        }
        ClickAction::Nudge(d, dir) if d < 2 => {
            app.active_deck = d;
            audio.engine.lock().unwrap().decks[d].nudge = if dir < 0 { 0.96 } else { 1.04 };
        }
        ClickAction::BeatJump(d, beats) if d < 2 => {
            app.active_deck = d;
            audio.engine.lock().unwrap().decks[d].beat_jump(beats as f64);
        }
        ClickAction::TapTempo(d) if d < 2 => {
            app.active_deck = d;
            audio.engine.lock().unwrap().decks[d].tap_tempo();
        }
        ClickAction::DoubleHalfBpm(d) if d < 2 => {
            app.active_deck = d;
            audio.engine.lock().unwrap().decks[d].double_or_half_bpm();
        }
        ClickAction::EqStep(d, band, dir) if d < 2 => {
            app.active_deck = d;
            let delta = dir as f32 * 2.0;
            let mut eng = audio.engine.lock().unwrap();
            match band {
                0 => {
                    let v = eng.decks[d].dsp.high_db + delta;
                    eng.decks[d].dsp.set_high_db(v);
                }
                1 => {
                    let v = eng.decks[d].dsp.mid_db + delta;
                    eng.decks[d].dsp.set_mid_db(v);
                }
                _ => {
                    let v = eng.decks[d].dsp.low_db + delta;
                    eng.decks[d].dsp.set_low_db(v);
                }
            }
        }
        ClickAction::EqKill(d, band) if d < 2 => {
            app.active_deck = d;
            let mut eng = audio.engine.lock().unwrap();
            match band {
                0 => eng.decks[d].dsp.toggle_kill_high(),
                1 => eng.decks[d].dsp.toggle_kill_mid(),
                _ => eng.decks[d].dsp.toggle_kill_low(),
            }
        }
        ClickAction::EqReset(d) if d < 2 => {
            app.active_deck = d;
            audio.engine.lock().unwrap().decks[d].dsp.reset_eq();
            app.set_status(format!("EQ Deck {} reseteado.", if d == 0 { 'A' } else { 'B' }));
        }
        ClickAction::FilterReset(which) => {
            let mut eng = audio.engine.lock().unwrap();
            if which == 0 || which == 2 {
                eng.decks[0].dsp.set_filter(0.0);
            }
            if which == 1 || which == 2 {
                eng.decks[1].dsp.set_filter(0.0);
            }
        }
        ClickAction::CrossfaderCenter => {
            audio.engine.lock().unwrap().crossfader = 0.0;
        }
        ClickAction::CrossfaderBar
        | ClickAction::DeckVolBar(_)
        | ClickAction::MasterVolBar
        | ClickAction::FilterBar(_)
        | ClickAction::SeekOverview(_) => {
            // Handled via drag path in handle_mouse
        }
        ClickAction::SelectBrowserTab(tab) => {
            app.browser_tab = tab;
            app.browser_index = 0;
        }
        ClickAction::SelectBrowserRow(idx) => {
            app.browser_index = idx;
            let now = Instant::now();
            let is_double = app
                .last_browser_click
                .map(|(prev_idx, t)| prev_idx == idx && now.duration_since(t) < Duration::from_millis(420))
                .unwrap_or(false);
            if is_double {
                app.last_browser_click = None;
                app.load_index_into(idx, app.active_deck, audio);
            } else {
                app.last_browser_click = Some((idx, now));
            }
        }
        ClickAction::LoadRowIntoDeck(idx, deck_idx) => {
            app.browser_index = idx;
            app.load_index_into(idx, deck_idx, audio);
        }
        ClickAction::AudioModalRow(row, dir) => {
            app.audio_modal_row = row;
            if dir != 0 {
                let forward = dir > 0;
                match row {
                    0 if !app.audio_devices.is_empty() => {
                        let len = app.audio_devices.len();
                        let cur = app.master_device_idx.unwrap_or(0);
                        app.master_device_idx = Some(if forward {
                            (cur + 1) % len
                        } else {
                            (cur + len - 1) % len
                        });
                    }
                    1 => app.cue_mode = app.cue_mode.next(),
                    2 if !app.audio_devices.is_empty() => {
                        let len = app.audio_devices.len();
                        let cur = app.cue_device_idx.unwrap_or(0);
                        app.cue_device_idx = Some(if forward {
                            (cur + 1) % len
                        } else {
                            (cur + len - 1) % len
                        });
                    }
                    3 => {
                        let mut eng = audio.engine.lock().unwrap();
                        eng.cue_mix = (eng.cue_mix + if forward { 0.1 } else { -0.1 }).clamp(0.0, 1.0);
                    }
                    4 => {
                        let mut eng = audio.engine.lock().unwrap();
                        eng.cue_vol = (eng.cue_vol + if forward { 0.05 } else { -0.05 }).clamp(0.0, 1.0);
                    }
                    _ => {}
                }
            }
        }
        ClickAction::AudioApply => {
            let m_dev = app
                .master_device_idx
                .and_then(|i| app.audio_devices.get(i))
                .map(|s| s.as_str());
            let c_dev = app
                .cue_device_idx
                .and_then(|i| app.audio_devices.get(i))
                .map(|s| s.as_str());
            match audio.restart_streams(m_dev, app.cue_mode, c_dev) {
                Ok(()) => {
                    app.set_status("Audio CoreAudio reiniciado correctamente.");
                    app.show_audio_modal = false;
                }
                Err(e) => app.set_status(format!("Error de audio: {}", e)),
            }
        }
        ClickAction::MidiCyclePort => {
            app.midi_ports = midi::list_ports();
            if app.midi_ports.is_empty() {
                app.set_status("No se detectaron puertos MIDI.");
            } else {
                let cur = app
                    .midi
                    .connected_name
                    .as_ref()
                    .and_then(|n| app.midi_ports.iter().position(|p| p == n))
                    .unwrap_or(app.midi_ports.len() - 1);
                let next = (cur + 1) % app.midi_ports.len();
                match app.midi.connect_port(next, app.midi_tx.clone()) {
                    Ok(n) => app.set_status(format!("MIDI conectado: {}", n)),
                    Err(e) => app.set_status(e),
                }
            }
        }
        ClickAction::MidiArmLearn(idx) => {
            app.midi_target_idx = idx;
            let targets = MidiTarget::all();
            if let Some(&t) = targets.get(idx) {
                app.midi.learn_target = Some(t);
                app.set_status(format!("Mueve un knob o botón para asignar '{}'", t.label()));
            }
        }
        ClickAction::MidiClearTarget(idx) => {
            app.midi_target_idx = idx;
            let targets = MidiTarget::all();
            if let Some(&t) = targets.get(idx) {
                app.midi.clear_target(t);
                app.set_status(format!("Asignación MIDI eliminada para {}", t.label()));
            }
        }
        ClickAction::SearchSubmit => {
            let q = app.search_input.trim().to_string();
            app.show_search = false;
            if !q.is_empty() {
                app.browser_tab = BrowserTab::YouTube;
                app.yt_searching = true;
                app.set_status(format!("Buscando '{}' en YouTube…", q));
                let tx = app.search_tx.clone();
                thread::spawn(move || {
                    let _ = tx.send(search_youtube(&q));
                });
            }
        }
        _ => {}
    }
}

fn handle_mouse(app: &mut App, audio: &mut AudioSystem, mouse: MouseEvent) {
    let col = mouse.column;
    let row = mouse.row;

    match mouse.kind {
        MouseEventKind::Down(MouseButton::Left) => {
            if let Some(hb) = ui::find_hit(&app.hit_boxes, col, row) {
                match hb.action {
                    ClickAction::CrossfaderBar
                    | ClickAction::DeckVolBar(_)
                    | ClickAction::MasterVolBar
                    | ClickAction::FilterBar(_)
                    | ClickAction::SeekOverview(_) => {
                        app.active_drag = Some((hb.action, hb.rect));
                        let frac = ui::hit_fraction(hb.rect, col);
                        apply_drag_action(audio, hb.action, frac);
                    }
                    _ => apply_click_action(app, audio, hb),
                }
            }
        }
        MouseEventKind::Drag(MouseButton::Left) => {
            if let Some((act, rect)) = app.active_drag {
                let frac = ui::hit_fraction(rect, col);
                apply_drag_action(audio, act, frac);
            }
        }
        MouseEventKind::Up(MouseButton::Left) => {
            app.active_drag = None;
        }
        MouseEventKind::ScrollUp => {
            if app.show_audio_modal {
                app.audio_modal_row = app.audio_modal_row.saturating_sub(1);
            } else if app.show_midi_modal {
                app.midi_target_idx = app.midi_target_idx.saturating_sub(1);
            } else if row >= app.browser_area.y {
                app.browser_index = app.browser_index.saturating_sub(1);
            } else {
                let mut eng = audio.engine.lock().unwrap();
                eng.crossfader = (eng.crossfader - 0.05).clamp(-1.0, 1.0);
            }
        }
        MouseEventKind::ScrollDown => {
            if app.show_audio_modal {
                app.audio_modal_row = (app.audio_modal_row + 1).min(4);
            } else if app.show_midi_modal {
                let max = MidiTarget::all().len().saturating_sub(1);
                app.midi_target_idx = (app.midi_target_idx + 1).min(max);
            } else if row >= app.browser_area.y {
                let len = app.current_browser_items().len();
                if len > 0 {
                    app.browser_index = (app.browser_index + 1).min(len - 1);
                }
            } else {
                let mut eng = audio.engine.lock().unwrap();
                eng.crossfader = (eng.crossfader + 0.05).clamp(-1.0, 1.0);
            }
        }
        _ => {}
    }
}

fn handle_key(app: &mut App, audio: &mut AudioSystem, key: KeyEvent) {
    if key.kind != KeyEventKind::Press {
        return;
    }

    // Modal handling first
    if app.show_search {
        match key.code {
            KeyCode::Esc => app.show_search = false,
            KeyCode::Enter => {
                let q = app.search_input.trim().to_string();
                app.show_search = false;
                if !q.is_empty() {
                    app.browser_tab = BrowserTab::YouTube;
                    app.yt_searching = true;
                    app.set_status(format!("Buscando '{}' en YouTube…", q));
                    let tx = app.search_tx.clone();
                    thread::spawn(move || {
                        let _ = tx.send(search_youtube(&q));
                    });
                }
            }
            KeyCode::Backspace => {
                app.search_input.pop();
            }
            KeyCode::Char(c) => app.search_input.push(c),
            _ => {}
        }
        return;
    }

    if app.show_help {
        if matches!(key.code, KeyCode::Esc | KeyCode::Char('?') | KeyCode::Enter | KeyCode::Char('q')) {
            app.show_help = false;
        }
        return;
    }

    if app.show_audio_modal {
        match key.code {
            KeyCode::Esc | KeyCode::Char('O') => app.show_audio_modal = false,
            KeyCode::Up | KeyCode::Char('k') => {
                app.audio_modal_row = app.audio_modal_row.saturating_sub(1);
            }
            KeyCode::Down | KeyCode::Char('j') => {
                app.audio_modal_row = (app.audio_modal_row + 1).min(5);
            }
            KeyCode::Left | KeyCode::Right | KeyCode::Enter => {
                let forward = key.code != KeyCode::Left;
                match app.audio_modal_row {
                    0 => {
                        if !app.audio_devices.is_empty() {
                            let len = app.audio_devices.len();
                            let cur = app.master_device_idx.unwrap_or(0);
                            app.master_device_idx = Some(if forward {
                                (cur + 1) % len
                            } else {
                                (cur + len - 1) % len
                            });
                        }
                    }
                    1 => {
                        app.cue_mode = app.cue_mode.next();
                    }
                    2 => {
                        if !app.audio_devices.is_empty() {
                            let len = app.audio_devices.len();
                            let cur = app.cue_device_idx.unwrap_or(0);
                            app.cue_device_idx = Some(if forward {
                                (cur + 1) % len
                            } else {
                                (cur + len - 1) % len
                            });
                        }
                    }
                    3 => {
                        let d = if forward { 0.1 } else { -0.1 };
                        let mut eng = audio.engine.lock().unwrap();
                        eng.cue_mix = (eng.cue_mix + d).clamp(0.0, 1.0);
                    }
                    4 => {
                        let d = if forward { 0.05 } else { -0.05 };
                        let mut eng = audio.engine.lock().unwrap();
                        eng.cue_vol = (eng.cue_vol + d).clamp(0.0, 1.0);
                    }
                    5 if key.code == KeyCode::Enter => {
                        let m_dev = app
                            .master_device_idx
                            .and_then(|i| app.audio_devices.get(i))
                            .map(|s| s.as_str());
                        let c_dev = app
                            .cue_device_idx
                            .and_then(|i| app.audio_devices.get(i))
                            .map(|s| s.as_str());
                        match audio.restart_streams(m_dev, app.cue_mode, c_dev) {
                            Ok(()) => {
                                app.set_status("Audio CoreAudio reiniciado correctamente.");
                                app.show_audio_modal = false;
                            }
                            Err(e) => app.set_status(format!("Error de audio: {}", e)),
                        }
                    }
                    _ => {}
                }
            }
            _ => {}
        }
        return;
    }

    if app.show_midi_modal {
        let targets = MidiTarget::all();
        match key.code {
            KeyCode::Esc | KeyCode::Char('M') => {
                app.midi.learn_target = None;
                app.show_midi_modal = false;
            }
            KeyCode::Up | KeyCode::Char('k') => {
                app.midi_target_idx = app.midi_target_idx.saturating_sub(1);
            }
            KeyCode::Down | KeyCode::Char('j') => {
                app.midi_target_idx = (app.midi_target_idx + 1).min(targets.len().saturating_sub(1));
            }
            KeyCode::Enter => {
                if let Some(&t) = targets.get(app.midi_target_idx) {
                    app.midi.learn_target = Some(t);
                    app.set_status(format!("Mueve un knob o botón para asignar '{}'", t.label()));
                }
            }
            KeyCode::Char('x') => {
                if let Some(&t) = targets.get(app.midi_target_idx) {
                    app.midi.clear_target(t);
                    app.set_status(format!("Asignación MIDI eliminada para {}", t.label()));
                }
            }
            KeyCode::Tab => {
                app.midi_ports = midi::list_ports();
                if app.midi_ports.is_empty() {
                    app.set_status("No se detectaron puertos MIDI.");
                } else {
                    let cur = app
                        .midi
                        .connected_name
                        .as_ref()
                        .and_then(|n| app.midi_ports.iter().position(|p| p == n))
                        .unwrap_or(app.midi_ports.len() - 1);
                    let next = (cur + 1) % app.midi_ports.len();
                    match app.midi.connect_port(next, app.midi_tx.clone()) {
                        Ok(n) => app.set_status(format!("MIDI conectado: {}", n)),
                        Err(e) => app.set_status(e),
                    }
                }
            }
            _ => {}
        }
        return;
    }

    // Main console shortcuts
    if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('c') {
        app.should_quit = true;
        return;
    }

    let d_idx = app.active_deck;
    match key.code {
        KeyCode::Char('Q') => app.should_quit = true,
        KeyCode::Char('?') => app.show_help = true,
        KeyCode::Char('/') => {
            app.search_input.clear();
            app.show_search = true;
        }
        KeyCode::Char('O') => {
            app.audio_devices = audio::list_output_devices();
            app.show_audio_modal = true;
        }
        KeyCode::Char('M') => {
            app.midi_ports = midi::list_ports();
            app.show_midi_modal = true;
        }
        KeyCode::Tab => {
            app.active_deck = 1 - app.active_deck;
        }
        KeyCode::Char(' ') => {
            let mut eng = audio.engine.lock().unwrap();
            eng.decks[d_idx].toggle_play();
            let playing = eng.decks[d_idx].playing;
            drop(eng);
            if playing {
                pause_yt_daemon_if_playing();
            }
        }
        KeyCode::Left => {
            let mut eng = audio.engine.lock().unwrap();
            eng.crossfader = (eng.crossfader - 0.1).clamp(-1.0, 1.0);
        }
        KeyCode::Right => {
            let mut eng = audio.engine.lock().unwrap();
            eng.crossfader = (eng.crossfader + 0.1).clamp(-1.0, 1.0);
        }
        KeyCode::Up => {
            app.browser_index = app.browser_index.saturating_sub(1);
        }
        KeyCode::Down => {
            let len = app.current_browser_items().len();
            if len > 0 {
                app.browser_index = (app.browser_index + 1).min(len - 1);
            }
        }
        KeyCode::Char('a') => app.load_selected_into(0, audio),
        KeyCode::Char('b') => app.load_selected_into(1, audio),
        KeyCode::Enter => app.load_selected_into(app.active_deck, audio),
        KeyCode::Char('1') if key.modifiers.contains(KeyModifiers::ALT) => {
            app.browser_tab = BrowserTab::Local;
            app.browser_index = 0;
        }
        KeyCode::Char('2') if key.modifiers.contains(KeyModifiers::ALT) => {
            app.browser_tab = BrowserTab::YouTube;
            app.browser_index = 0;
        }
        KeyCode::Char('3') if key.modifiers.contains(KeyModifiers::ALT) => {
            app.browser_tab = BrowserTab::Queue;
            app.browser_index = 0;
        }
        KeyCode::Char('1') => audio.engine.lock().unwrap().decks[d_idx].trigger_hot_cue(0),
        KeyCode::Char('2') => audio.engine.lock().unwrap().decks[d_idx].trigger_hot_cue(1),
        KeyCode::Char('3') => audio.engine.lock().unwrap().decks[d_idx].trigger_hot_cue(2),
        KeyCode::Char('4') => audio.engine.lock().unwrap().decks[d_idx].trigger_hot_cue(3),
        KeyCode::Char('!') => audio.engine.lock().unwrap().decks[d_idx].dsp.toggle_kill_high(),
        KeyCode::Char('@') => audio.engine.lock().unwrap().decks[d_idx].dsp.toggle_kill_mid(),
        KeyCode::Char('#') => audio.engine.lock().unwrap().decks[d_idx].dsp.toggle_kill_low(),
        KeyCode::Char('h') => {
            let mut eng = audio.engine.lock().unwrap();
            let v = eng.decks[d_idx].dsp.high_db + 2.0;
            eng.decks[d_idx].dsp.set_high_db(v);
        }
        KeyCode::Char('H') => {
            let mut eng = audio.engine.lock().unwrap();
            let v = eng.decks[d_idx].dsp.high_db - 2.0;
            eng.decks[d_idx].dsp.set_high_db(v);
        }
        KeyCode::Char('j') => {
            let mut eng = audio.engine.lock().unwrap();
            let v = eng.decks[d_idx].dsp.mid_db + 2.0;
            eng.decks[d_idx].dsp.set_mid_db(v);
        }
        KeyCode::Char('J') => {
            let mut eng = audio.engine.lock().unwrap();
            let v = eng.decks[d_idx].dsp.mid_db - 2.0;
            eng.decks[d_idx].dsp.set_mid_db(v);
        }
        KeyCode::Char('k') => {
            let mut eng = audio.engine.lock().unwrap();
            let v = eng.decks[d_idx].dsp.low_db + 2.0;
            eng.decks[d_idx].dsp.set_low_db(v);
        }
        KeyCode::Char('K') => {
            let mut eng = audio.engine.lock().unwrap();
            let v = eng.decks[d_idx].dsp.low_db - 2.0;
            eng.decks[d_idx].dsp.set_low_db(v);
        }
        KeyCode::Char('f') => {
            let mut eng = audio.engine.lock().unwrap();
            let v = eng.decks[d_idx].dsp.filter - 0.1;
            eng.decks[d_idx].dsp.set_filter(v);
        }
        KeyCode::Char('g') => {
            let mut eng = audio.engine.lock().unwrap();
            let v = eng.decks[d_idx].dsp.filter + 0.1;
            eng.decks[d_idx].dsp.set_filter(v);
        }
        KeyCode::Char('r') => {
            audio.engine.lock().unwrap().decks[d_idx].dsp.reset_eq();
            app.set_status("EQ y filtro reseteados.");
        }
        KeyCode::Char('[') => audio.engine.lock().unwrap().decks[d_idx].adjust_tempo(-0.005),
        KeyCode::Char(']') => audio.engine.lock().unwrap().decks[d_idx].adjust_tempo(0.005),
        KeyCode::Char('{') => audio.engine.lock().unwrap().decks[d_idx].nudge = 0.96,
        KeyCode::Char('}') => audio.engine.lock().unwrap().decks[d_idx].nudge = 1.04,
        KeyCode::Char('0') => audio.engine.lock().unwrap().decks[d_idx].set_tempo(1.0),
        KeyCode::Char('s') => {
            let mut eng = audio.engine.lock().unwrap();
            let target = eng.decks[1 - d_idx].effective_bpm();
            eng.decks[d_idx].sync_to_bpm(target);
            app.set_status(format!(
                "Deck {} sincronizado a {:.1} BPM",
                if d_idx == 0 { 'A' } else { 'B' },
                eng.decks[d_idx].effective_bpm()
            ));
        }
        KeyCode::Char('c') => {
            let mut eng = audio.engine.lock().unwrap();
            eng.decks[d_idx].cue_enabled = !eng.decks[d_idx].cue_enabled;
        }
        KeyCode::Char('l') => audio.engine.lock().unwrap().decks[d_idx].toggle_loop(),
        KeyCode::Char(',') => audio.engine.lock().unwrap().decks[d_idx].halve_loop(),
        KeyCode::Char('.') => audio.engine.lock().unwrap().decks[d_idx].double_loop(),
        KeyCode::Char('<') => audio.engine.lock().unwrap().decks[d_idx].beat_jump(-4.0),
        KeyCode::Char('>') => audio.engine.lock().unwrap().decks[d_idx].beat_jump(4.0),
        KeyCode::Char('t') => audio.engine.lock().unwrap().decks[d_idx].tap_tempo(),
        KeyCode::Char('T') => audio.engine.lock().unwrap().decks[d_idx].double_or_half_bpm(),
        KeyCode::Char('-') => {
            let mut eng = audio.engine.lock().unwrap();
            eng.decks[d_idx].volume = (eng.decks[d_idx].volume - 0.05).clamp(0.0, 1.0);
        }
        KeyCode::Char('=') => {
            let mut eng = audio.engine.lock().unwrap();
            eng.decks[d_idx].volume = (eng.decks[d_idx].volume + 0.05).clamp(0.0, 1.0);
        }
        KeyCode::Char('_') => {
            let mut eng = audio.engine.lock().unwrap();
            eng.master_vol = (eng.master_vol - 0.05).clamp(0.0, 1.0);
        }
        KeyCode::Char('+') => {
            let mut eng = audio.engine.lock().unwrap();
            eng.master_vol = (eng.master_vol + 0.05).clamp(0.0, 1.0);
        }
        KeyCode::Char('R') => {
            app.palette = DjPalette::from_sequoia_theme();
            app.local_items = scan_local_music();
            let (q, r) = fetch_yt_queue();
            app.yt_queue = q;
            if !r.is_empty() {
                app.yt_results = r;
            }
            app.set_status("Biblioteca ~/Music, cola y tema actualizados.");
        }
        KeyCode::Char('q') => {
            app.browser_tab = BrowserTab::Local;
            app.browser_index = 0;
        }
        KeyCode::Char('w') => {
            app.browser_tab = BrowserTab::YouTube;
            app.browser_index = 0;
        }
        KeyCode::Char('e') => {
            app.browser_tab = BrowserTab::Queue;
            app.browser_index = 0;
        }
        KeyCode::Char('$') => {
            let mut eng = audio.engine.lock().unwrap();
            eng.decks[d_idx].clear_hot_cue(0);
            eng.decks[d_idx].clear_hot_cue(1);
            eng.decks[d_idx].clear_hot_cue(2);
            eng.decks[d_idx].clear_hot_cue(3);
            app.set_status("Hot Cues borrados.");
        }
        _ => {}
    }
}

fn run_tui(track_a: Option<PathBuf>, track_b: Option<PathBuf>) -> io::Result<()> {
    let mut audio = match AudioSystem::new() {
        Ok(a) => a,
        Err(e) => {
            eprintln!("Error iniciando audio CoreAudio: {}", e);
            std::process::exit(1);
        }
    };

    let mut app = App::new(&audio);

    if let Some(p) = track_a {
        audio.engine.lock().unwrap().decks[0].loading_label =
            Some(p.file_name().and_then(|s| s.to_str()).unwrap_or("A").to_string());
        load_path_async(0, p, app.load_tx.clone());
    }
    if let Some(p) = track_b {
        audio.engine.lock().unwrap().decks[1].loading_label =
            Some(p.file_name().and_then(|s| s.to_str()).unwrap_or("B").to_string());
        load_path_async(1, p, app.load_tx.clone());
    }

    // Install panic hook to always restore terminal cleanly
    let orig_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let _ = disable_raw_mode();
        let _ = execute!(io::stdout(), LeaveAlternateScreen, DisableMouseCapture);
        orig_hook(info);
    }));

    enable_raw_mode()?;
    let mut stdout = io::stdout();
    execute!(stdout, EnterAlternateScreen, EnableMouseCapture)?;
    let backend = CrosstermBackend::new(stdout);
    let mut terminal = Terminal::new(backend)?;

    let tick_rate = Duration::from_millis(33); // ~30 fps
    while !app.should_quit {
        // Drain completed track loads
        while let Ok(lr) = app.load_rx.try_recv() {
            let mut eng = audio.engine.lock().unwrap();
            match lr.result {
                Ok(buf) => {
                    let title = buf.title.clone();
                    let bpm = buf.bpm;
                    eng.decks[lr.deck_idx].load_track(buf);
                    drop(eng);
                    app.set_status(format!(
                        "Deck {} listo: {} ({:.1} BPM)",
                        if lr.deck_idx == 0 { 'A' } else { 'B' },
                        title,
                        bpm
                    ));
                }
                Err(err) => {
                    eng.decks[lr.deck_idx].loading_label = None;
                    drop(eng);
                    app.set_status(format!("Error cargando pista: {}", err));
                }
            }
        }

        // Drain completed YouTube searches
        while let Ok(sr) = app.search_rx.try_recv() {
            app.yt_searching = false;
            match sr {
                Ok(items) => {
                    let n = items.len();
                    app.yt_results = items;
                    app.browser_index = 0;
                    app.browser_tab = BrowserTab::YouTube;
                    app.set_status(format!("{} resultados de YouTube.", n));
                }
                Err(e) => app.set_status(e),
            }
        }

        // Drain MIDI messages
        while let Ok(msg) = app.midi_rx.try_recv() {
            let mut eng = audio.engine.lock().unwrap();
            if let Some(note) = app.midi.handle_msg(msg, &mut eng) {
                drop(eng);
                app.set_status(note);
            }
        }

        // Expire transient status banner
        if let Some(until) = app.status_until {
            if Instant::now() >= until {
                app.status_msg = None;
                app.status_until = None;
            }
        }

        app.sync_snapshots(&audio);
        let mut drawn_hits = Vec::new();
        let mut drawn_browser = Rect::default();
        terminal.draw(|f| {
            let (h, b) = ui::draw(f, &app);
            drawn_hits = h;
            drawn_browser = b;
        })?;
        app.hit_boxes = drawn_hits;
        app.browser_area = drawn_browser;

        if event::poll(tick_rate)? {
            match event::read()? {
                Event::Key(key) => handle_key(&mut app, &mut audio, key),
                Event::Mouse(mouse) => handle_mouse(&mut app, &mut audio, mouse),
                _ => {}
            }
        }
    }

    disable_raw_mode()?;
    execute!(terminal.backend_mut(), LeaveAlternateScreen, DisableMouseCapture)?;
    terminal.show_cursor()?;
    drop(audio);
    Ok(())
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();

    if args.iter().any(|a| a == "--list-devices") {
        let outs = audio::list_output_devices();
        let midi_ports = midi::list_ports();
        println!(
            "{}",
            serde_json::to_string_pretty(&json!({
                "audio_outputs": outs,
                "midi_inputs": midi_ports,
            }))
            .unwrap()
        );
        return;
    }

    if let Some(pos) = args.iter().position(|a| a == "--analyze") {
        let Some(path_str) = args.get(pos + 1) else {
            eprintln!("Uso: sequoia-dj --analyze <archivo>");
            std::process::exit(1);
        };
        let path = PathBuf::from(path_str);
        let title = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("Track");
        match analysis::decode_and_analyze(&path, title, "Local", title, "local") {
            Ok(tb) => {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&json!({
                        "title": tb.title,
                        "sample_rate": tb.sample_rate,
                        "total_frames": tb.total_frames,
                        "duration_sec": (tb.duration_sec * 100.0).round() / 100.0,
                        "bpm": tb.bpm,
                        "first_beat_sec": (tb.first_beat_sec * 1000.0).round() / 1000.0,
                        "waveform_bins": tb.waveform.len(),
                    }))
                    .unwrap()
                );
            }
            Err(e) => {
                eprintln!("Error analizando {}: {}", path.display(), e);
                std::process::exit(1);
            }
        }
        return;
    }

    let track_a = args.first().map(PathBuf::from);
    let track_b = args.get(1).map(PathBuf::from);
    if let Err(e) = run_tui(track_a, track_b) {
        eprintln!("Error en sequoia-dj: {}", e);
        std::process::exit(1);
    }
}
