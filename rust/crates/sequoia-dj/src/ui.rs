use crate::analysis::WaveBin;
use crate::audio::CueOutputMode;
use crate::library::BrowserTab;
use crate::midi::MidiTarget;
use crate::App;
use ratatui::layout::{Alignment, Constraint, Direction, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Borders, Clear, Paragraph, Wrap};
use ratatui::Frame;
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

#[derive(Debug, Clone, Copy)]
pub struct DjPalette {
    pub fg_primary: Color,
    pub fg_secondary: Color,
    pub fg_muted: Color,
    pub fg_on_accent: Color,
    pub pill_bg: Color,
    pub pill_fg: Color,
    pub pill_dim_bg: Color,
    pub pill_danger_bg: Color,
    pub pill_danger_fg: Color,
    pub active_bg: Color,
    pub active_fg: Color,
    pub selected_bg: Color,
    pub modal_bg: Color,
    pub border_subtle: Color,
    pub border_active: Color,
    pub deck_a: Color,
    pub deck_b: Color,
    pub ok: Color,
    pub warn: Color,
    pub hot: Color,
    pub cold: Color,
    pub loop_bg: Color,
    pub wave_bass: Color,
    pub wave_high: Color,
    pub beat_tick: Color,
}

fn parse_hex_rgb(hex: &str) -> Option<(u8, u8, u8)> {
    let h = hex.trim().trim_start_matches('#');
    if h.len() != 6 {
        return None;
    }
    let r = u8::from_str_radix(&h[0..2], 16).ok()?;
    let g = u8::from_str_radix(&h[2..4], 16).ok()?;
    let b = u8::from_str_radix(&h[4..6], 16).ok()?;
    Some((r, g, b))
}

impl DjPalette {
    pub fn light() -> Self {
        Self {
            fg_primary: Color::Rgb(0x28, 0x29, 0x30),
            fg_secondary: Color::Rgb(0x45, 0x47, 0x52),
            fg_muted: Color::Rgb(0x6e, 0x72, 0x80),
            fg_on_accent: Color::Rgb(0xf8, 0xf9, 0xfc),
            pill_bg: Color::Rgb(0xdc, 0xdf, 0xe8),
            pill_fg: Color::Rgb(0x28, 0x29, 0x30),
            pill_dim_bg: Color::Rgb(0xe6, 0xe8, 0xef),
            pill_danger_bg: Color::Rgb(0xf2, 0xd8, 0xda),
            pill_danger_fg: Color::Rgb(0x9e, 0x1c, 0x16),
            active_bg: Color::Rgb(0x28, 0x29, 0x30),
            active_fg: Color::Rgb(0xf8, 0xf9, 0xfc),
            selected_bg: Color::Rgb(0xd5, 0xd5, 0xdf),
            modal_bg: Color::Rgb(0xf7, 0xf8, 0xfb),
            border_subtle: Color::Rgb(0xb8, 0xbc, 0xc9),
            border_active: Color::Rgb(0x28, 0x29, 0x30),
            deck_a: Color::Rgb(0x1c, 0x6b, 0x94),
            deck_b: Color::Rgb(0x8a, 0x2d, 0x78),
            ok: Color::Rgb(0x1e, 0x6f, 0x49),
            warn: Color::Rgb(0xb0, 0x65, 0x10),
            hot: Color::Rgb(0xb4, 0x23, 0x18),
            cold: Color::Rgb(0x2b, 0x5b, 0x84),
            loop_bg: Color::Rgb(0xd6, 0xec, 0xde),
            wave_bass: Color::Rgb(0xc9, 0x40, 0x32),
            wave_high: Color::Rgb(0x4a, 0x64, 0x82),
            beat_tick: Color::Rgb(0x9d, 0xa2, 0xb3),
        }
    }

    pub fn dark() -> Self {
        Self {
            fg_primary: Color::Rgb(0xee, 0xf0, 0xf6),
            fg_secondary: Color::Rgb(0xb6, 0xba, 0xc8),
            fg_muted: Color::Rgb(0x78, 0x7d, 0x90),
            fg_on_accent: Color::Rgb(0x0c, 0x0e, 0x14),
            pill_bg: Color::Rgb(0x26, 0x2a, 0x36),
            pill_fg: Color::Rgb(0xee, 0xf0, 0xf6),
            pill_dim_bg: Color::Rgb(0x1c, 0x1f, 0x29),
            pill_danger_bg: Color::Rgb(0x3d, 0x1e, 0x22),
            pill_danger_fg: Color::Rgb(0xf8, 0x71, 0x71),
            active_bg: Color::Rgb(0xee, 0xf0, 0xf6),
            active_fg: Color::Rgb(0x12, 0x14, 0x1a),
            selected_bg: Color::Rgb(0x2b, 0x30, 0x40),
            modal_bg: Color::Rgb(0x14, 0x16, 0x1e),
            border_subtle: Color::Rgb(0x38, 0x3d, 0x4d),
            border_active: Color::Rgb(0xee, 0xf0, 0xf6),
            deck_a: Color::Rgb(0x38, 0xbd, 0xf8),
            deck_b: Color::Rgb(0xe8, 0x79, 0xf9),
            ok: Color::Rgb(0x34, 0xd3, 0x99),
            warn: Color::Rgb(0xfb, 0xbf, 0x24),
            hot: Color::Rgb(0xf8, 0x71, 0x71),
            cold: Color::Rgb(0x60, 0xa5, 0xfa),
            loop_bg: Color::Rgb(0x16, 0x36, 0x24),
            wave_bass: Color::Rgb(0xff, 0x6e, 0x5a),
            wave_high: Color::Rgb(0xdc, 0xeb, 0xff),
            beat_tick: Color::Rgb(0x5a, 0x5f, 0x6e),
        }
    }

    pub fn from_sequoia_theme() -> Self {
        let theme = sequoia_core::load_theme();
        if let Some(bg) = theme.get("background").and_then(|s| parse_hex_rgb(s)) {
            let lum = 0.299 * bg.0 as f32 + 0.587 * bg.1 as f32 + 0.114 * bg.2 as f32;
            if lum >= 135.0 {
                return Self::light();
            }
            return Self::dark();
        }
        Self::light()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClickAction {
    Noop,
    OpenAudioModal,
    OpenMidiModal,
    OpenSearchModal,
    OpenHelpModal,
    RefreshLibrary,
    Quit,
    CloseModal,
    FocusDeck(usize),
    TogglePlay(usize),
    ToggleCue(usize),
    SyncDeck(usize),
    ToggleLoop(usize),
    HalveLoop(usize),
    DoubleLoop(usize),
    HotCue(usize, usize),
    ClearHotCues(usize),
    TempoStep(usize, i8),
    TempoReset(usize),
    Nudge(usize, i8),
    BeatJump(usize, i8),
    TapTempo(usize),
    DoubleHalfBpm(usize),
    SeekOverview(usize),
    EqStep(usize, u8, i8), // deck, band (0=HI,1=MID,2=LOW), dir
    EqKill(usize, u8),
    EqReset(usize),
    FilterBar(usize),
    FilterReset(usize), // 0=A, 1=B, 2=both
    DeckVolBar(usize),
    MasterVolBar,
    CrossfaderBar,
    CrossfaderCenter,
    SelectBrowserTab(BrowserTab),
    SelectBrowserRow(usize),
    LoadRowIntoDeck(usize, usize), // row_idx, deck_idx
    AudioModalRow(usize, i8),      // row, dir (-1,0,+1)
    AudioApply,
    MidiCyclePort,
    MidiArmLearn(usize),
    MidiClearTarget(usize),
    SearchSubmit,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HitBox {
    pub rect: Rect,
    pub action: ClickAction,
}

pub fn hit_fraction(rect: Rect, col: u16) -> f32 {
    if rect.width <= 1 {
        return 0.5;
    }
    let rel = col.saturating_sub(rect.x) as f32;
    (rel / (rect.width - 1) as f32).clamp(0.0, 1.0)
}

pub fn find_hit(boxes: &[HitBox], col: u16, row: u16) -> Option<HitBox> {
    for hb in boxes.iter().rev() {
        let r = hb.rect;
        if col >= r.x
            && col < r.x.saturating_add(r.width)
            && row >= r.y
            && row < r.y.saturating_add(r.height)
        {
            return Some(*hb);
        }
    }
    None
}

fn push_btn(
    hits: &mut Vec<HitBox>,
    spans: &mut Vec<Span<'static>>,
    x: &mut u16,
    y: u16,
    max_x: u16,
    text: String,
    style: Style,
    action: Option<ClickAction>,
) {
    if *x >= max_x {
        return;
    }
    let avail = max_x.saturating_sub(*x) as usize;
    let raw_w = text.width();
    let final_text = if raw_w > avail {
        truncate_width(&text, avail)
    } else {
        text
    };
    let w = final_text.width() as u16;
    if w == 0 {
        return;
    }
    if let Some(act) = action {
        hits.push(HitBox {
            rect: Rect::new(*x, y, w, 1),
            action: act,
        });
    }
    *x = x.saturating_add(w);
    spans.push(Span::styled(final_text, style));
}

#[derive(Clone)]
pub struct DeckSnapshot {
    pub title: String,
    pub artist: String,
    pub source: String,
    pub loading_label: Option<String>,
    pub has_track: bool,
    pub playing: bool,
    pub playhead_sec: f64,
    pub duration_sec: f64,
    pub base_bpm: f64,
    pub effective_bpm: f64,
    pub first_beat_sec: f64,
    pub tempo: f64,
    pub volume: f32,
    pub cue_enabled: bool,
    pub hot_cues_sec: [Option<f64>; 4],
    pub loop_active: bool,
    pub loop_beats: f64,
    pub loop_start_sec: f64,
    pub loop_end_sec: f64,
    pub low_db: f32,
    pub mid_db: f32,
    pub high_db: f32,
    pub kill_low: bool,
    pub kill_mid: bool,
    pub kill_high: bool,
    pub filter: f32,
    pub vu_l: f32,
    pub vu_r: f32,
    pub waveform: Vec<WaveBin>,
}

fn fmt_time(sec: f64) -> String {
    let s = sec.max(0.0).floor() as u64;
    let m = s / 60;
    let r = s % 60;
    format!("{}:{:02}", m, r)
}

fn eq_bar_str(db: f32, killed: bool, width: usize, pal: &DjPalette) -> (String, Color) {
    if killed {
        return ("×".repeat(width), pal.hot);
    }
    let norm = ((db + 24.0) / 36.0).clamp(0.0, 1.0);
    let filled = (norm * width as f32).round() as usize;
    let mut s = String::with_capacity(width * 3);
    for i in 0..width {
        s.push(if i < filled { '▰' } else { '▱' });
    }
    let color = if db > 2.5 {
        pal.warn
    } else if db < -6.0 {
        pal.cold
    } else {
        pal.fg_primary
    };
    (s, color)
}

fn vu_meter_line(label: &str, level: f32, width: usize, pal: &DjPalette) -> Line<'static> {
    let norm = level.clamp(0.0, 1.0);
    let filled = (norm * width as f32).round() as usize;
    let mut spans = Vec::with_capacity(width + 2);
    spans.push(Span::styled(
        format!("{} ", label),
        Style::default().fg(pal.fg_muted),
    ));
    for i in 0..width {
        let ratio = (i + 1) as f32 / width.max(1) as f32;
        if i < filled {
            let col = if ratio > 0.85 {
                pal.hot
            } else if ratio > 0.65 {
                pal.warn
            } else {
                pal.ok
            };
            spans.push(Span::styled("▮", Style::default().fg(col)));
        } else {
            spans.push(Span::styled("▯", Style::default().fg(pal.border_subtle)));
        }
    }
    Line::from(spans)
}

fn band_color(bin: WaveBin, accent: Color, pal: &DjPalette) -> Color {
    if bin.low >= bin.mid && bin.low >= bin.high {
        if bin.low > 0.55 {
            pal.wave_bass
        } else {
            accent
        }
    } else if bin.high > bin.mid {
        pal.wave_high
    } else {
        accent
    }
}

pub fn draw(frame: &mut Frame, app: &App) -> (Vec<HitBox>, Rect) {
    let root = frame.area();
    let pal = &app.palette;
    let mut hits = Vec::with_capacity(180);

    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(3),
            Constraint::Min(15),
            Constraint::Min(8),
            Constraint::Length(1),
        ])
        .split(root);

    draw_header(frame, app, pal, chunks[0], &mut hits);
    draw_console(frame, app, pal, chunks[1], &mut hits);
    let browser_inner = draw_browser(frame, app, pal, chunks[2], &mut hits);
    draw_footer(frame, app, pal, chunks[3]);

    if app.show_search || app.show_audio_modal || app.show_midi_modal || app.show_help {
        hits.push(HitBox {
            rect: root,
            action: ClickAction::CloseModal,
        });
        if app.show_search {
            draw_search_modal(frame, app, pal, root, &mut hits);
        } else if app.show_audio_modal {
            draw_audio_modal(frame, app, pal, root, &mut hits);
        } else if app.show_midi_modal {
            draw_midi_modal(frame, app, pal, root, &mut hits);
        } else if app.show_help {
            draw_help_modal(frame, pal, root, &mut hits);
        }
    }

    (hits, browser_inner)
}

fn draw_header(
    frame: &mut Frame,
    app: &App,
    pal: &DjPalette,
    area: Rect,
    hits: &mut Vec<HitBox>,
) {
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(pal.border_subtle));
    let inner = block.inner(area);
    frame.render_widget(block, area);
    if inner.height == 0 || inner.width < 10 {
        return;
    }

    let master_bpm = if app.snap_a.playing && !app.snap_b.playing {
        app.snap_a.effective_bpm
    } else if app.snap_b.playing && !app.snap_a.playing {
        app.snap_b.effective_bpm
    } else if app.crossfader > 0.2 {
        app.snap_b.effective_bpm
    } else {
        app.snap_a.effective_bpm
    };

    let cue_label = match app.cue_mode {
        CueOutputMode::Off => " Cue: Off ".to_string(),
        CueOutputMode::SplitMono => " Cue: L/R ".to_string(),
        CueOutputMode::DualDevice => {
            if app.active_cue_name.is_empty() {
                " Cue: Dual ".to_string()
            } else {
                format!(" Cue: {} ", truncate_width(&app.active_cue_name, 10))
            }
        }
    };

    let midi_str = app
        .midi
        .connected_name
        .as_deref()
        .map(|n| format!(" MIDI: {} ", truncate_width(n, 10)))
        .unwrap_or_else(|| " MIDI: Off ".to_string());

    let pill = Style::default().fg(pal.pill_fg).bg(pal.pill_bg);
    let max_x = inner.x.saturating_add(inner.width);
    let mut x = inner.x;
    let y = inner.y;
    let mut spans = Vec::new();

    push_btn(
        hits,
        &mut spans,
        &mut x,
        y,
        max_x,
        " SEQUOIA DJ ".to_string(),
        Style::default()
            .fg(pal.active_fg)
            .bg(pal.active_bg)
            .add_modifier(Modifier::BOLD),
        None,
    );
    push_btn(hits, &mut spans, &mut x, y, max_x, "  ".into(), Style::default(), None);
    push_btn(
        hits,
        &mut spans,
        &mut x,
        y,
        max_x,
        format!("{:.1} BPM", master_bpm),
        Style::default()
            .fg(pal.fg_primary)
            .add_modifier(Modifier::BOLD),
        None,
    );
    push_btn(hits, &mut spans, &mut x, y, max_x, "  ".into(), Style::default(), None);
    push_btn(
        hits,
        &mut spans,
        &mut x,
        y,
        max_x,
        format!(" Out: {} ", truncate_width(&app.active_master_name, 12)),
        pill,
        Some(ClickAction::OpenAudioModal),
    );
    push_btn(hits, &mut spans, &mut x, y, max_x, " ".into(), Style::default(), None);
    push_btn(
        hits,
        &mut spans,
        &mut x,
        y,
        max_x,
        cue_label,
        if app.cue_mode == CueOutputMode::Off {
            pill
        } else {
            Style::default()
                .fg(pal.fg_on_accent)
                .bg(pal.warn)
                .add_modifier(Modifier::BOLD)
        },
        Some(ClickAction::OpenAudioModal),
    );
    push_btn(hits, &mut spans, &mut x, y, max_x, " ".into(), Style::default(), None);
    push_btn(
        hits,
        &mut spans,
        &mut x,
        y,
        max_x,
        midi_str,
        if app.midi.connected_name.is_some() {
            Style::default()
                .fg(pal.fg_on_accent)
                .bg(pal.ok)
                .add_modifier(Modifier::BOLD)
        } else {
            pill
        },
        Some(ClickAction::OpenMidiModal),
    );
    push_btn(hits, &mut spans, &mut x, y, max_x, " ".into(), Style::default(), None);
    push_btn(
        hits,
        &mut spans,
        &mut x,
        y,
        max_x,
        " / YT ".into(),
        Style::default().fg(pal.pill_danger_fg).bg(pal.pill_danger_bg),
        Some(ClickAction::OpenSearchModal),
    );
    push_btn(hits, &mut spans, &mut x, y, max_x, " ".into(), Style::default(), None);
    push_btn(
        hits,
        &mut spans,
        &mut x,
        y,
        max_x,
        " ↻ ".into(),
        Style::default().fg(pal.deck_a).bg(pal.pill_bg),
        Some(ClickAction::RefreshLibrary),
    );
    push_btn(hits, &mut spans, &mut x, y, max_x, " ".into(), Style::default(), None);
    push_btn(
        hits,
        &mut spans,
        &mut x,
        y,
        max_x,
        " ? ".into(),
        pill,
        Some(ClickAction::OpenHelpModal),
    );
    push_btn(hits, &mut spans, &mut x, y, max_x, "  ".into(), Style::default(), None);
    push_btn(
        hits,
        &mut spans,
        &mut x,
        y,
        max_x,
        if app.udp_active { "● FFT" } else { "○ FFT" }.into(),
        Style::default().fg(if app.udp_active { pal.ok } else { pal.fg_muted }),
        None,
    );

    if inner.width >= 6 {
        let q_label = " ✕ ";
        let qw = q_label.width() as u16;
        let qx = max_x.saturating_sub(qw);
        if qx > x {
            spans.push(Span::raw(" ".repeat((qx - x) as usize)));
            x = qx;
            push_btn(
                hits,
                &mut spans,
                &mut x,
                y,
                max_x,
                q_label.into(),
                Style::default()
                    .fg(pal.pill_danger_fg)
                    .bg(pal.pill_danger_bg)
                    .add_modifier(Modifier::BOLD),
                Some(ClickAction::Quit),
            );
        }
    }

    frame.render_widget(Paragraph::new(Line::from(spans)), inner);
}

fn draw_console(
    frame: &mut Frame,
    app: &App,
    pal: &DjPalette,
    area: Rect,
    hits: &mut Vec<HitBox>,
) {
    let cols = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([
            Constraint::Percentage(36),
            Constraint::Percentage(28),
            Constraint::Percentage(36),
        ])
        .split(area);

    draw_deck(
        frame,
        &app.snap_a,
        0,
        "DECK A",
        pal.deck_a,
        pal,
        app.active_deck == 0,
        cols[0],
        hits,
    );
    draw_mixer(frame, app, pal, cols[1], hits);
    draw_deck(
        frame,
        &app.snap_b,
        1,
        "DECK B",
        pal.deck_b,
        pal,
        app.active_deck == 1,
        cols[2],
        hits,
    );
}

#[allow(clippy::too_many_arguments)]
fn draw_deck(
    frame: &mut Frame,
    d: &DeckSnapshot,
    deck_idx: usize,
    name: &str,
    accent: Color,
    pal: &DjPalette,
    is_active: bool,
    area: Rect,
    hits: &mut Vec<HitBox>,
) {
    hits.push(HitBox {
        rect: area,
        action: ClickAction::FocusDeck(deck_idx),
    });

    let pill = Style::default().fg(pal.pill_fg).bg(pal.pill_bg);
    let state_tag = if let Some(ref lbl) = d.loading_label {
        format!(" ↻ {} ", truncate_width(lbl, 10))
    } else if d.playing {
        " ⏸ Pause ".to_string()
    } else if d.has_track {
        " ▶ Play ".to_string()
    } else {
        " Vacío ".to_string()
    };

    let border_style = if is_active {
        Style::default().fg(accent).add_modifier(Modifier::BOLD)
    } else {
        Style::default().fg(pal.border_subtle)
    };

    let block = Block::default()
        .title(Span::styled(
            format!(" {}{} ", name, if is_active { " •" } else { "" }),
            Style::default().fg(accent).add_modifier(Modifier::BOLD),
        ))
        .title_alignment(Alignment::Left)
        .borders(Borders::ALL)
        .border_type(if is_active {
            BorderType::Thick
        } else {
            BorderType::Rounded
        })
        .border_style(border_style);

    let inner = block.inner(area);
    frame.render_widget(block, area);

    if inner.height < 7 || inner.width < 16 {
        return;
    }

    let rows = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(1), // 0: Title + Play button
            Constraint::Length(1), // 1: Artist + Time + BeatJump
            Constraint::Length(1), // 2: BPM + Tempo/Nudge/Tap/x2
            Constraint::Min(3),    // 3: Zoomed waveform
            Constraint::Length(1), // 4: Overview seekbar
            Constraint::Length(1), // 5: SYNC / CUE / LOOP buttons
            Constraint::Length(1), // 6: Hot Cue pads
        ])
        .split(inner);

    let max_x = inner.x.saturating_add(inner.width);

    // Row 0: Title + Play/Pause pill
    {
        let play_w = state_tag.width() as u16;
        let max_t = inner.width.saturating_sub(play_w + 1) as usize;
        let mut x = rows[0].x;
        let mut spans = Vec::new();
        push_btn(
            hits,
            &mut spans,
            &mut x,
            rows[0].y,
            max_x,
            fit_width(&d.title, max_t),
            Style::default()
                .fg(pal.fg_primary)
                .add_modifier(Modifier::BOLD),
            None,
        );
        push_btn(hits, &mut spans, &mut x, rows[0].y, max_x, " ".into(), Style::default(), None);
        let play_style = if d.playing {
            Style::default()
                .fg(pal.fg_on_accent)
                .bg(accent)
                .add_modifier(Modifier::BOLD)
        } else if d.loading_label.is_some() {
            Style::default()
                .fg(pal.fg_on_accent)
                .bg(pal.warn)
                .add_modifier(Modifier::BOLD)
        } else if d.has_track {
            Style::default()
                .fg(pal.active_fg)
                .bg(pal.active_bg)
                .add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(pal.fg_muted).bg(pal.pill_dim_bg)
        };
        push_btn(
            hits,
            &mut spans,
            &mut x,
            rows[0].y,
            max_x,
            state_tag,
            play_style,
            Some(ClickAction::TogglePlay(deck_idx)),
        );
        frame.render_widget(Paragraph::new(Line::from(spans)), rows[0]);
    }

    // Row 1: Artist + Time + Beat Jump
    {
        let rem = (d.duration_sec - d.playhead_sec).max(0.0);
        let time_str = format!("{} / -{}", fmt_time(d.playhead_sec), fmt_time(rem));
        let ctrl_w = time_str.width() as u16 + 9; // " " + " « " + " " + " » "
        let max_a = inner.width.saturating_sub(ctrl_w) as usize;
        let mut x = rows[1].x;
        let mut spans = Vec::new();
        push_btn(
            hits,
            &mut spans,
            &mut x,
            rows[1].y,
            max_x,
            fit_width(&d.artist, max_a),
            Style::default().fg(pal.fg_secondary),
            None,
        );
        push_btn(hits, &mut spans, &mut x, rows[1].y, max_x, " ".into(), Style::default(), None);
        push_btn(
            hits,
            &mut spans,
            &mut x,
            rows[1].y,
            max_x,
            time_str,
            Style::default().fg(accent).add_modifier(Modifier::BOLD),
            None,
        );
        push_btn(hits, &mut spans, &mut x, rows[1].y, max_x, " ".into(), Style::default(), None);
        push_btn(
            hits,
            &mut spans,
            &mut x,
            rows[1].y,
            max_x,
            " « ".into(),
            pill,
            Some(ClickAction::BeatJump(deck_idx, -4)),
        );
        push_btn(hits, &mut spans, &mut x, rows[1].y, max_x, " ".into(), Style::default(), None);
        push_btn(
            hits,
            &mut spans,
            &mut x,
            rows[1].y,
            max_x,
            " » ".into(),
            pill,
            Some(ClickAction::BeatJump(deck_idx, 4)),
        );
        frame.render_widget(Paragraph::new(Line::from(spans)), rows[1]);
    }

    // Row 2: BPM + clean spaced Tempo / Nudge / Tap / x2 pills
    {
        let pitch_pct = (d.tempo - 1.0) * 100.0;
        let mut x = rows[2].x;
        let mut spans = Vec::new();
        push_btn(
            hits,
            &mut spans,
            &mut x,
            rows[2].y,
            max_x,
            format!("{:.1} ", d.effective_bpm),
            Style::default()
                .fg(pal.fg_primary)
                .add_modifier(Modifier::BOLD),
            None,
        );
        push_btn(
            hits,
            &mut spans,
            &mut x,
            rows[2].y,
            max_x,
            format!("{:+.1}%  ", pitch_pct),
            Style::default().fg(pal.fg_muted),
            None,
        );
        push_btn(hits, &mut spans, &mut x, rows[2].y, max_x, " − ".into(), pill, Some(ClickAction::TempoStep(deck_idx, -1)));
        push_btn(hits, &mut spans, &mut x, rows[2].y, max_x, " ".into(), Style::default(), None);
        push_btn(hits, &mut spans, &mut x, rows[2].y, max_x, " 0% ".into(), pill, Some(ClickAction::TempoReset(deck_idx)));
        push_btn(hits, &mut spans, &mut x, rows[2].y, max_x, " ".into(), Style::default(), None);
        push_btn(hits, &mut spans, &mut x, rows[2].y, max_x, " + ".into(), pill, Some(ClickAction::TempoStep(deck_idx, 1)));
        push_btn(hits, &mut spans, &mut x, rows[2].y, max_x, "  ".into(), Style::default(), None);
        push_btn(hits, &mut spans, &mut x, rows[2].y, max_x, " ‹ ".into(), pill, Some(ClickAction::Nudge(deck_idx, -1)));
        push_btn(hits, &mut spans, &mut x, rows[2].y, max_x, " ".into(), Style::default(), None);
        push_btn(hits, &mut spans, &mut x, rows[2].y, max_x, " › ".into(), pill, Some(ClickAction::Nudge(deck_idx, 1)));
        push_btn(hits, &mut spans, &mut x, rows[2].y, max_x, "  ".into(), Style::default(), None);
        push_btn(
            hits,
            &mut spans,
            &mut x,
            rows[2].y,
            max_x,
            " TAP ".into(),
            Style::default()
                .fg(accent)
                .bg(pal.pill_bg)
                .add_modifier(Modifier::BOLD),
            Some(ClickAction::TapTempo(deck_idx)),
        );
        push_btn(hits, &mut spans, &mut x, rows[2].y, max_x, " ".into(), Style::default(), None);
        push_btn(hits, &mut spans, &mut x, rows[2].y, max_x, " ×2 ".into(), pill, Some(ClickAction::DoubleHalfBpm(deck_idx)));
        frame.render_widget(Paragraph::new(Line::from(spans)), rows[2]);
    }

    // Row 3: Scrolling zoomed waveform
    draw_zoomed_waveform(frame, d, accent, pal, rows[3]);

    // Row 4: Full-track overview seekbar
    draw_overview_bar(frame, d, accent, pal, rows[4]);
    hits.push(HitBox {
        rect: rows[4],
        action: ClickAction::SeekOverview(deck_idx),
    });

    // Row 5: Action buttons SYNC / CUE / LOOP / ÷2 / ×2
    {
        let mut x = rows[5].x;
        let mut spans = Vec::new();
        push_btn(
            hits,
            &mut spans,
            &mut x,
            rows[5].y,
            max_x,
            " SYNC ".into(),
            Style::default()
                .fg(pal.fg_on_accent)
                .bg(accent)
                .add_modifier(Modifier::BOLD),
            Some(ClickAction::SyncDeck(deck_idx)),
        );
        push_btn(hits, &mut spans, &mut x, rows[5].y, max_x, " ".into(), Style::default(), None);
        push_btn(
            hits,
            &mut spans,
            &mut x,
            rows[5].y,
            max_x,
            " CUE ".into(),
            if d.cue_enabled {
                Style::default()
                    .fg(pal.fg_on_accent)
                    .bg(pal.warn)
                    .add_modifier(Modifier::BOLD)
            } else {
                pill.add_modifier(Modifier::BOLD)
            },
            Some(ClickAction::ToggleCue(deck_idx)),
        );
        push_btn(hits, &mut spans, &mut x, rows[5].y, max_x, " ".into(), Style::default(), None);
        push_btn(
            hits,
            &mut spans,
            &mut x,
            rows[5].y,
            max_x,
            format!(" LOOP {}b ", d.loop_beats as u32),
            if d.loop_active {
                Style::default()
                    .fg(pal.fg_on_accent)
                    .bg(pal.ok)
                    .add_modifier(Modifier::BOLD)
            } else {
                pill.add_modifier(Modifier::BOLD)
            },
            Some(ClickAction::ToggleLoop(deck_idx)),
        );
        push_btn(hits, &mut spans, &mut x, rows[5].y, max_x, " ".into(), Style::default(), None);
        push_btn(hits, &mut spans, &mut x, rows[5].y, max_x, " ÷2 ".into(), pill, Some(ClickAction::HalveLoop(deck_idx)));
        push_btn(hits, &mut spans, &mut x, rows[5].y, max_x, " ".into(), Style::default(), None);
        push_btn(hits, &mut spans, &mut x, rows[5].y, max_x, " ×2 ".into(), pill, Some(ClickAction::DoubleLoop(deck_idx)));
        if d.source == "youtube" {
            push_btn(
                hits,
                &mut spans,
                &mut x,
                rows[5].y,
                max_x,
                "  YT".into(),
                Style::default().fg(pal.hot).add_modifier(Modifier::BOLD),
                None,
            );
        }
        frame.render_widget(Paragraph::new(Line::from(spans)), rows[5]);
    }

    // Row 6: Hot Cue pads 1..4 + clear ×
    {
        let mut x = rows[6].x;
        let mut spans = Vec::new();
        push_btn(
            hits,
            &mut spans,
            &mut x,
            rows[6].y,
            max_x,
            "CUE  ".into(),
            Style::default().fg(pal.fg_muted),
            None,
        );
        for i in 0..4 {
            let (label, style) = if let Some(sec) = d.hot_cues_sec[i] {
                (
                    format!(" {}:{} ", i + 1, fmt_time(sec)),
                    Style::default()
                        .fg(pal.fg_on_accent)
                        .bg(accent)
                        .add_modifier(Modifier::BOLD),
                )
            } else {
                (format!(" {} ", i + 1), pill)
            };
            push_btn(
                hits,
                &mut spans,
                &mut x,
                rows[6].y,
                max_x,
                label,
                style,
                Some(ClickAction::HotCue(deck_idx, i)),
            );
            push_btn(hits, &mut spans, &mut x, rows[6].y, max_x, " ".into(), Style::default(), None);
        }
        push_btn(
            hits,
            &mut spans,
            &mut x,
            rows[6].y,
            max_x,
            " × ".into(),
            Style::default().fg(pal.pill_danger_fg).bg(pal.pill_danger_bg),
            Some(ClickAction::ClearHotCues(deck_idx)),
        );
        frame.render_widget(Paragraph::new(Line::from(spans)), rows[6]);
    }
}

fn draw_zoomed_waveform(
    frame: &mut Frame,
    d: &DeckSnapshot,
    accent: Color,
    pal: &DjPalette,
    area: Rect,
) {
    let w = area.width as usize;
    let h = area.height as usize;
    if w == 0 || h == 0 {
        return;
    }

    if d.waveform.is_empty() || d.duration_sec <= 0.01 {
        let empty = Paragraph::new("─".repeat(w))
            .style(Style::default().fg(pal.border_subtle))
            .alignment(Alignment::Center);
        let mid_y = area.y + (h / 2) as u16;
        frame.render_widget(empty, Rect::new(area.x, mid_y, area.width, 1));
        return;
    }

    let window_sec = 8.0_f64;
    let sec_per_col = window_sec / w as f64;
    let center_col = w / 2;
    let beat_sec = 60.0 / d.base_bpm.max(40.0);
    let n_bins = d.waveform.len();
    let mid_row = h / 2;

    let mut lines: Vec<Line> = Vec::with_capacity(h);
    for row in 0..h {
        let dist_from_mid = (row as isize - mid_row as isize).unsigned_abs();
        let threshold = (dist_from_mid as f32) / (mid_row.max(1) as f32 + 0.5);
        let mut spans: Vec<Span> = Vec::with_capacity(w);

        for col in 0..w {
            let t = d.playhead_sec + (col as isize - center_col as isize) as f64 * sec_per_col;
            let in_loop = d.loop_active && t >= d.loop_start_sec && t <= d.loop_end_sec;
            let bg = if in_loop { pal.loop_bg } else { Color::Reset };

            if col == center_col {
                spans.push(Span::styled(
                    "┃",
                    Style::default()
                        .fg(pal.fg_primary)
                        .bg(bg)
                        .add_modifier(Modifier::BOLD),
                ));
                continue;
            }

            if t < 0.0 || t >= d.duration_sec {
                spans.push(Span::styled(" ", Style::default().bg(bg)));
                continue;
            }

            let is_beat = {
                let rel = (t - d.first_beat_sec).rem_euclid(beat_sec);
                rel < sec_per_col * 0.65 || (beat_sec - rel) < sec_per_col * 0.35
            };

            let bin_idx = ((t / d.duration_sec) * n_bins as f64) as usize;
            let bin = d.waveform[bin_idx.min(n_bins - 1)];
            let amp = bin.peak;

            let (ch, fg) = if amp >= threshold + 0.14 {
                ("█", band_color(bin, accent, pal))
            } else if amp >= threshold && threshold > 0.0 {
                ("▓", band_color(bin, accent, pal))
            } else if row == mid_row {
                if is_beat {
                    ("┼", pal.fg_primary)
                } else {
                    ("─", pal.border_subtle)
                }
            } else if is_beat {
                ("│", pal.beat_tick)
            } else {
                (" ", Color::Reset)
            };

            spans.push(Span::styled(ch, Style::default().fg(fg).bg(bg)));
        }
        lines.push(Line::from(spans));
    }

    frame.render_widget(Paragraph::new(lines), area);
}

fn draw_overview_bar(
    frame: &mut Frame,
    d: &DeckSnapshot,
    accent: Color,
    pal: &DjPalette,
    area: Rect,
) {
    let w = area.width as usize;
    if w < 4 {
        return;
    }
    let dur = d.duration_sec.max(0.01);
    let play_col = ((d.playhead_sec / dur) * (w - 1) as f64).round() as usize;
    let mut spans = Vec::with_capacity(w);

    for col in 0..w {
        let t = (col as f64 / w as f64) * dur;
        let cue_num = d.hot_cues_sec.iter().position(|c| {
            if let Some(sec) = c {
                let c_col = ((*sec / dur) * (w - 1) as f64).round() as usize;
                c_col == col
            } else {
                false
            }
        });
        if col == play_col.min(w - 1) {
            spans.push(Span::styled(
                "▼",
                Style::default()
                    .fg(pal.fg_primary)
                    .add_modifier(Modifier::BOLD),
            ));
        } else if let Some(n) = cue_num {
            let label = char::from_digit((n + 1) as u32, 10).unwrap_or('*');
            spans.push(Span::styled(
                label.to_string(),
                Style::default().fg(pal.fg_on_accent).bg(accent),
            ));
        } else if d.loop_active && t >= d.loop_start_sec && t <= d.loop_end_sec {
            spans.push(Span::styled("═", Style::default().fg(pal.ok)));
        } else {
            let ch = if col < play_col { "━" } else { "─" };
            let fg = if col < play_col {
                accent
            } else {
                pal.border_subtle
            };
            spans.push(Span::styled(ch, Style::default().fg(fg)));
        }
    }

    frame.render_widget(Paragraph::new(Line::from(spans)), area);
}

fn slider_str(val: f32, width: usize) -> String {
    if width == 0 {
        return String::new();
    }
    let pos = (val.clamp(0.0, 1.0) * (width.saturating_sub(1)) as f32).round() as usize;
    let mut s = String::with_capacity(width * 3);
    for i in 0..width {
        s.push(if i == pos {
            '●'
        } else if i < pos {
            '━'
        } else {
            '─'
        });
    }
    s
}

fn draw_mixer(
    frame: &mut Frame,
    app: &App,
    pal: &DjPalette,
    area: Rect,
    hits: &mut Vec<HitBox>,
) {
    let block = Block::default()
        .title(Span::styled(
            " MIXER ",
            Style::default()
                .fg(pal.fg_primary)
                .add_modifier(Modifier::BOLD),
        ))
        .title_alignment(Alignment::Center)
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(pal.border_subtle));

    let inner = block.inner(area);
    frame.render_widget(block, area);

    if inner.width < 18 || inner.height < 11 {
        return;
    }

    let rows = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(1), // 0: R A — EQ — B R
            Constraint::Length(1), // 1: HI
            Constraint::Length(1), // 2: MID
            Constraint::Length(1), // 3: LOW
            Constraint::Length(1), // 4: Filter A | F0 | Filter B
            Constraint::Length(1), // 5: Deck A Vol slider
            Constraint::Length(1), // 6: Deck B Vol slider
            Constraint::Length(1), // 7: Master Vol slider
            Constraint::Length(1), // 8: Stereo VU L/R
            Constraint::Length(1), // 9: FFT mini-bars
            Constraint::Min(1),    // 10: Crossfader + C
        ])
        .split(inner);

    let max_x = inner.x.saturating_add(inner.width);
    let pill = Style::default().fg(pal.pill_fg).bg(pal.pill_bg);

    // Row 0: R   A ── EQ ── B   R
    {
        let mut x = rows[0].x;
        let mut spans = Vec::new();
        push_btn(
            hits,
            &mut spans,
            &mut x,
            rows[0].y,
            max_x,
            " R ".into(),
            Style::default()
                .fg(pal.deck_a)
                .bg(pal.pill_bg)
                .add_modifier(Modifier::BOLD),
            Some(ClickAction::EqReset(0)),
        );
        let mid_w = inner.width.saturating_sub(6) as usize;
        push_btn(
            hits,
            &mut spans,
            &mut x,
            rows[0].y,
            max_x,
            format!("{:^width$}", "A ── EQ ── B", width = mid_w),
            Style::default().fg(pal.fg_muted),
            None,
        );
        push_btn(
            hits,
            &mut spans,
            &mut x,
            rows[0].y,
            max_x,
            " R ".into(),
            Style::default()
                .fg(pal.deck_b)
                .bg(pal.pill_bg)
                .add_modifier(Modifier::BOLD),
            Some(ClickAction::EqReset(1)),
        );
        frame.render_widget(Paragraph::new(Line::from(spans)), rows[0]);
    }

    // Rows 1..=3: HI / MID / LOW with crisp spaced - bar + K
    let eq_defs: [(u8, &str, f32, bool, f32, bool); 3] = [
        (0, "HI ", app.snap_a.high_db, app.snap_a.kill_high, app.snap_b.high_db, app.snap_b.kill_high),
        (1, "MID", app.snap_a.mid_db, app.snap_a.kill_mid, app.snap_b.mid_db, app.snap_b.kill_mid),
        (2, "LOW", app.snap_a.low_db, app.snap_a.kill_low, app.snap_b.low_db, app.snap_b.kill_low),
    ];
    let show_bars = inner.width >= 24;
    let bar_w = if show_bars {
        ((inner.width.saturating_sub(19)) / 2).clamp(2, 6) as usize
    } else {
        0
    };

    for (idx, &(band, label, a_db, a_k, b_db, b_k)) in eq_defs.iter().enumerate() {
        let r = rows[1 + idx];
        let mut x = r.x;
        let mut spans = Vec::new();
        let (sa, ca) = eq_bar_str(a_db, a_k, bar_w, pal);
        let (sb, cb) = eq_bar_str(b_db, b_k, bar_w, pal);
        let used = (if show_bars { bar_w * 2 } else { 0 }) + 19;
        let left_pad = inner.width.saturating_sub(used as u16) / 2;
        if left_pad > 0 {
            push_btn(
                hits,
                &mut spans,
                &mut x,
                r.y,
                max_x,
                " ".repeat(left_pad as usize),
                Style::default(),
                None,
            );
        }

        let kill_style = |killed: bool| {
            if killed {
                Style::default()
                    .fg(pal.fg_on_accent)
                    .bg(pal.hot)
                    .add_modifier(Modifier::BOLD)
            } else {
                Style::default()
                    .fg(pal.pill_danger_fg)
                    .bg(pal.pill_danger_bg)
                    .add_modifier(Modifier::BOLD)
            }
        };

        // Deck A: - bar + K
        push_btn(hits, &mut spans, &mut x, r.y, max_x, "-".into(), pill, Some(ClickAction::EqStep(0, band, -1)));
        if show_bars {
            push_btn(hits, &mut spans, &mut x, r.y, max_x, sa, Style::default().fg(ca), None);
        }
        push_btn(hits, &mut spans, &mut x, r.y, max_x, "+".into(), pill, Some(ClickAction::EqStep(0, band, 1)));
        push_btn(hits, &mut spans, &mut x, r.y, max_x, " ".into(), Style::default(), None);
        push_btn(hits, &mut spans, &mut x, r.y, max_x, "K".into(), kill_style(a_k), Some(ClickAction::EqKill(0, band)));

        push_btn(
            hits,
            &mut spans,
            &mut x,
            r.y,
            max_x,
            format!(" {} ", label),
            Style::default().fg(pal.fg_muted),
            None,
        );

        // Deck B: K - bar +
        push_btn(hits, &mut spans, &mut x, r.y, max_x, "K".into(), kill_style(b_k), Some(ClickAction::EqKill(1, band)));
        push_btn(hits, &mut spans, &mut x, r.y, max_x, " ".into(), Style::default(), None);
        push_btn(hits, &mut spans, &mut x, r.y, max_x, "-".into(), pill, Some(ClickAction::EqStep(1, band, -1)));
        if show_bars {
            push_btn(hits, &mut spans, &mut x, r.y, max_x, sb, Style::default().fg(cb), None);
        }
        push_btn(hits, &mut spans, &mut x, r.y, max_x, "+".into(), pill, Some(ClickAction::EqStep(1, band, 1)));

        frame.render_widget(Paragraph::new(Line::from(spans)), r);
    }

    // Row 4: Bipolar Filter bars A | F0 | B
    {
        let r = rows[4];
        let mut x = r.x;
        let mut spans = Vec::new();
        let fw = ((inner.width.saturating_sub(6)) / 2).max(4) as usize;
        let fa_norm = (app.snap_a.filter + 1.0) * 0.5;
        let fb_norm = (app.snap_b.filter + 1.0) * 0.5;
        let fa_col = if app.snap_a.filter.abs() < 0.02 {
            pal.fg_muted
        } else if app.snap_a.filter < 0.0 {
            pal.cold
        } else {
            pal.warn
        };
        let fb_col = if app.snap_b.filter.abs() < 0.02 {
            pal.fg_muted
        } else if app.snap_b.filter < 0.0 {
            pal.cold
        } else {
            pal.warn
        };
        push_btn(
            hits,
            &mut spans,
            &mut x,
            r.y,
            max_x,
            slider_str(fa_norm, fw),
            Style::default().fg(fa_col),
            Some(ClickAction::FilterBar(0)),
        );
        push_btn(hits, &mut spans, &mut x, r.y, max_x, " ".into(), Style::default(), None);
        push_btn(
            hits,
            &mut spans,
            &mut x,
            r.y,
            max_x,
            " F0 ".into(),
            pill,
            Some(ClickAction::FilterReset(2)),
        );
        push_btn(hits, &mut spans, &mut x, r.y, max_x, " ".into(), Style::default(), None);
        push_btn(
            hits,
            &mut spans,
            &mut x,
            r.y,
            max_x,
            slider_str(fb_norm, fw),
            Style::default().fg(fb_col),
            Some(ClickAction::FilterBar(1)),
        );
        frame.render_widget(Paragraph::new(Line::from(spans)), r);
    }

    // Rows 5..7: Volume sliders
    let vol_w = inner.width.saturating_sub(8).max(4) as usize;
    let draw_vol_row = |frame: &mut Frame,
                        hits: &mut Vec<HitBox>,
                        r: Rect,
                        lbl: &str,
                        val: f32,
                        col: Color,
                        action: ClickAction| {
        let mut x = r.x;
        let mut spans = Vec::new();
        push_btn(
            hits,
            &mut spans,
            &mut x,
            r.y,
            max_x,
            format!("{} ", lbl),
            Style::default().fg(col).add_modifier(Modifier::BOLD),
            None,
        );
        push_btn(
            hits,
            &mut spans,
            &mut x,
            r.y,
            max_x,
            slider_str(val, vol_w),
            Style::default().fg(col),
            Some(action),
        );
        push_btn(
            hits,
            &mut spans,
            &mut x,
            r.y,
            max_x,
            format!(" {:>3}%", (val * 100.0).round() as i32),
            Style::default().fg(pal.fg_secondary),
            None,
        );
        frame.render_widget(Paragraph::new(Line::from(spans)), r);
    };

    draw_vol_row(frame, hits, rows[5], "A ", app.snap_a.volume, pal.deck_a, ClickAction::DeckVolBar(0));
    draw_vol_row(frame, hits, rows[6], "B ", app.snap_b.volume, pal.deck_b, ClickAction::DeckVolBar(1));
    draw_vol_row(frame, hits, rows[7], "M ", app.master_vol, pal.fg_primary, ClickAction::MasterVolBar);

    // Row 8: Stereo VU L / R
    {
        let half = (inner.width.saturating_sub(5) / 2).max(3) as usize;
        let mut combined = vu_meter_line("L", app.master_vu_l, half, pal).spans;
        combined.push(Span::raw(" "));
        combined.extend(vu_meter_line("R", app.master_vu_r, half, pal).spans);
        frame.render_widget(Paragraph::new(Line::from(combined)), rows[8]);
    }

    // Row 9: 12-band Master FFT mini-bars
    {
        let blocks = ['▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'];
        let mut fft_spans = Vec::with_capacity(14);
        fft_spans.push(Span::styled("FFT ", Style::default().fg(pal.fg_muted)));
        for &b in &app.master_bands {
            let idx = ((b.clamp(0.0, 1.0) * 7.0).round() as usize).min(7);
            let col = if b > 0.72 {
                pal.hot
            } else if b > 0.45 {
                pal.warn
            } else {
                pal.deck_a
            };
            fft_spans.push(Span::styled(format!("{} ", blocks[idx]), Style::default().fg(col)));
        }
        frame.render_widget(
            Paragraph::new(Line::from(fft_spans)).alignment(Alignment::Center),
            rows[9],
        );
    }

    // Row 10: Crossfader + clean C pill
    {
        let r = rows[10];
        let xf_w = inner.width.saturating_sub(8).max(5) as usize;
        let xf_pos = (((app.crossfader + 1.0) * 0.5) * (xf_w - 1) as f32).round() as usize;
        let mut xf_str = String::with_capacity(xf_w * 3);
        for i in 0..xf_w {
            xf_str.push(if i == xf_pos.min(xf_w - 1) { '█' } else { '─' });
        }
        let mut x = r.x;
        let mut spans = Vec::new();
        push_btn(
            hits,
            &mut spans,
            &mut x,
            r.y,
            max_x,
            "A ".into(),
            Style::default().fg(pal.deck_a).add_modifier(Modifier::BOLD),
            None,
        );
        push_btn(
            hits,
            &mut spans,
            &mut x,
            r.y,
            max_x,
            xf_str,
            Style::default().fg(pal.fg_primary),
            Some(ClickAction::CrossfaderBar),
        );
        push_btn(
            hits,
            &mut spans,
            &mut x,
            r.y,
            max_x,
            " B ".into(),
            Style::default().fg(pal.deck_b).add_modifier(Modifier::BOLD),
            None,
        );
        push_btn(
            hits,
            &mut spans,
            &mut x,
            r.y,
            max_x,
            " C ".into(),
            pill.add_modifier(Modifier::BOLD),
            Some(ClickAction::CrossfaderCenter),
        );
        frame.render_widget(Paragraph::new(Line::from(spans)), r);
    }
}

fn draw_browser(
    frame: &mut Frame,
    app: &App,
    pal: &DjPalette,
    area: Rect,
    hits: &mut Vec<HitBox>,
) -> Rect {
    let tab_style = |active: bool| {
        if active {
            Style::default()
                .fg(pal.active_fg)
                .bg(pal.active_bg)
                .add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(pal.pill_fg).bg(pal.pill_bg)
        }
    };

    let mut tx = area.x.saturating_add(1);
    let ty = area.y;
    let max_tx = area.x.saturating_add(area.width.saturating_sub(1));
    let mut title_spans = Vec::new();
    push_btn(hits, &mut title_spans, &mut tx, ty, max_tx, " ".into(), Style::default(), None);
    push_btn(
        hits,
        &mut title_spans,
        &mut tx,
        ty,
        max_tx,
        format!(" 1 ~/Music ({}) ", app.local_items.len()),
        tab_style(app.browser_tab == BrowserTab::Local),
        Some(ClickAction::SelectBrowserTab(BrowserTab::Local)),
    );
    push_btn(hits, &mut title_spans, &mut tx, ty, max_tx, " ".into(), Style::default(), None);
    push_btn(
        hits,
        &mut title_spans,
        &mut tx,
        ty,
        max_tx,
        format!(" 2 YouTube ({}) ", app.yt_results.len()),
        tab_style(app.browser_tab == BrowserTab::YouTube),
        Some(ClickAction::SelectBrowserTab(BrowserTab::YouTube)),
    );
    push_btn(hits, &mut title_spans, &mut tx, ty, max_tx, " ".into(), Style::default(), None);
    push_btn(
        hits,
        &mut title_spans,
        &mut tx,
        ty,
        max_tx,
        format!(" 3 Cola ({}) ", app.yt_queue.len()),
        tab_style(app.browser_tab == BrowserTab::Queue),
        Some(ClickAction::SelectBrowserTab(BrowserTab::Queue)),
    );
    push_btn(hits, &mut title_spans, &mut tx, ty, max_tx, " ".into(), Style::default(), None);
    push_btn(
        hits,
        &mut title_spans,
        &mut tx,
        ty,
        max_tx,
        " / Buscar ".into(),
        Style::default().fg(pal.pill_danger_fg).bg(pal.pill_danger_bg),
        Some(ClickAction::OpenSearchModal),
    );
    push_btn(hits, &mut title_spans, &mut tx, ty, max_tx, " ".into(), Style::default(), None);
    push_btn(
        hits,
        &mut title_spans,
        &mut tx,
        ty,
        max_tx,
        " ↻ ".into(),
        Style::default().fg(pal.deck_a).bg(pal.pill_bg),
        Some(ClickAction::RefreshLibrary),
    );
    push_btn(hits, &mut title_spans, &mut tx, ty, max_tx, " ".into(), Style::default(), None);

    let block = Block::default()
        .title(Line::from(title_spans))
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(pal.border_subtle));
    let inner = block.inner(area);
    frame.render_widget(block, area);

    let items = app.current_browser_items();
    if items.is_empty() {
        let msg = match app.browser_tab {
            BrowserTab::Local => "No hay archivos de audio en ~/Music.",
            BrowserTab::YouTube => {
                if app.yt_searching {
                    "Buscando en YouTube…"
                } else {
                    "Pulsa / o clic en Buscar para buscar en YouTube."
                }
            }
            BrowserTab::Queue => "Cola de sequoia-yt vacía (pulsa ↻ para refrescar).",
        };
        frame.render_widget(
            Paragraph::new(msg)
                .style(Style::default().fg(pal.fg_muted))
                .alignment(Alignment::Center),
            inner,
        );
        return inner;
    }

    let visible = inner.height as usize;
    let sel = app.browser_index.min(items.len().saturating_sub(1));
    let start = if sel >= visible { sel + 1 - visible } else { 0 };
    let end = (start + visible).min(items.len());
    let max_x = inner.x.saturating_add(inner.width);

    for (offset, item) in items[start..end].iter().enumerate() {
        let idx = start + offset;
        let is_sel = idx == sel;
        let y = inner.y + offset as u16;
        let row_rect = Rect::new(inner.x, y, inner.width, 1);

        let badge = if item.source == "youtube" {
            ("YT ", Style::default().fg(pal.hot).add_modifier(Modifier::BOLD))
        } else {
            ("LO ", Style::default().fg(pal.ok).add_modifier(Modifier::BOLD))
        };
        let dur = if item.duration > 0.0 {
            fmt_time(item.duration)
        } else {
            "  -- ".to_string()
        };
        // Exact column budget: "▸ " (2) + badge (3) + text + " 12:34 " (7) + " A " (3) + " " (1) + " B " (3) = 19 fixed cols
        let text_w = inner.width.saturating_sub(19) as usize;
        let label = format!("{} — {}", item.title, item.artist);
        let row_style = if is_sel {
            Style::default()
                .bg(pal.selected_bg)
                .fg(pal.fg_primary)
                .add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(pal.fg_secondary)
        };
        let badge_style = if is_sel {
            badge.1.bg(pal.selected_bg)
        } else {
            badge.1
        };

        let mut x = inner.x;
        let mut spans = Vec::new();
        push_btn(
            hits,
            &mut spans,
            &mut x,
            y,
            max_x,
            if is_sel { "▸ " } else { "  " }.into(),
            row_style,
            Some(ClickAction::SelectBrowserRow(idx)),
        );
        push_btn(
            hits,
            &mut spans,
            &mut x,
            y,
            max_x,
            badge.0.into(),
            badge_style,
            Some(ClickAction::SelectBrowserRow(idx)),
        );
        push_btn(
            hits,
            &mut spans,
            &mut x,
            y,
            max_x,
            fit_width(&label, text_w),
            row_style,
            Some(ClickAction::SelectBrowserRow(idx)),
        );
        push_btn(
            hits,
            &mut spans,
            &mut x,
            y,
            max_x,
            format!(" {:>5} ", dur),
            if is_sel {
                Style::default().fg(pal.fg_secondary).bg(pal.selected_bg)
            } else {
                Style::default().fg(pal.fg_muted)
            },
            Some(ClickAction::SelectBrowserRow(idx)),
        );
        push_btn(
            hits,
            &mut spans,
            &mut x,
            y,
            max_x,
            " A ".into(),
            Style::default()
                .fg(pal.fg_on_accent)
                .bg(pal.deck_a)
                .add_modifier(Modifier::BOLD),
            Some(ClickAction::LoadRowIntoDeck(idx, 0)),
        );
        push_btn(hits, &mut spans, &mut x, y, max_x, " ".into(), Style::default(), None);
        push_btn(
            hits,
            &mut spans,
            &mut x,
            y,
            max_x,
            " B ".into(),
            Style::default()
                .fg(pal.fg_on_accent)
                .bg(pal.deck_b)
                .add_modifier(Modifier::BOLD),
            Some(ClickAction::LoadRowIntoDeck(idx, 1)),
        );
        frame.render_widget(Paragraph::new(Line::from(spans)), row_rect);
    }

    inner
}

fn draw_footer(frame: &mut Frame, app: &App, pal: &DjPalette, area: Rect) {
    let text = if let Some(ref msg) = app.status_msg {
        Span::styled(
            format!(" {}", msg),
            Style::default().fg(pal.warn).add_modifier(Modifier::BOLD),
        )
    } else {
        Span::styled(
            " Clic/arrastre en botones, sliders y overview · Doble-clic carga · Rueda: scroll · Teclas: Space Tab ←/→ h/j/k !/@/# f/g 1-4 l s / O M ? Q",
            Style::default().fg(pal.fg_muted),
        )
    };
    frame.render_widget(Paragraph::new(Line::from(text)), area);
}

fn centered_rect(percent_x: u16, height: u16, r: Rect) -> Rect {
    let popup_w = ((r.width as u32 * percent_x as u32) / 100)
        .max(42)
        .min(r.width as u32) as u16;
    let popup_h = height.min(r.height);
    let x = r.x + r.width.saturating_sub(popup_w) / 2;
    let y = r.y + r.height.saturating_sub(popup_h) / 2;
    Rect::new(x, y, popup_w, popup_h)
}

fn draw_search_modal(
    frame: &mut Frame,
    app: &App,
    pal: &DjPalette,
    root: Rect,
    hits: &mut Vec<HitBox>,
) {
    let area = centered_rect(65, 6, root);
    hits.push(HitBox {
        rect: area,
        action: ClickAction::Noop,
    });
    frame.render_widget(Clear, area);
    let block = Block::default()
        .title(" Buscar en YouTube ")
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(pal.deck_a))
        .style(Style::default().bg(pal.modal_bg).fg(pal.fg_primary));
    let inner = block.inner(area);
    frame.render_widget(block, area);

    let rows = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Min(1), Constraint::Length(1), Constraint::Length(1)])
        .split(inner);

    frame.render_widget(
        Paragraph::new(format!("> {}█", app.search_input)).style(Style::default().fg(pal.fg_primary)),
        rows[0],
    );

    let mut x = rows[2].x;
    let max_x = rows[2].x.saturating_add(rows[2].width);
    let mut spans = Vec::new();
    push_btn(
        hits,
        &mut spans,
        &mut x,
        rows[2].y,
        max_x,
        " Buscar ".into(),
        Style::default()
            .fg(pal.fg_on_accent)
            .bg(pal.deck_a)
            .add_modifier(Modifier::BOLD),
        Some(ClickAction::SearchSubmit),
    );
    push_btn(hits, &mut spans, &mut x, rows[2].y, max_x, "  ".into(), Style::default(), None);
    push_btn(
        hits,
        &mut spans,
        &mut x,
        rows[2].y,
        max_x,
        " ✕ Cancelar ".into(),
        Style::default().fg(pal.pill_danger_fg).bg(pal.pill_danger_bg),
        Some(ClickAction::CloseModal),
    );
    frame.render_widget(Paragraph::new(Line::from(spans)), rows[2]);
}

fn draw_audio_modal(
    frame: &mut Frame,
    app: &App,
    pal: &DjPalette,
    root: Rect,
    hits: &mut Vec<HitBox>,
) {
    let area = centered_rect(72, 12, root);
    hits.push(HitBox {
        rect: area,
        action: ClickAction::Noop,
    });
    frame.render_widget(Clear, area);
    let block = Block::default()
        .title(" Audio y Preescucha (clic en ◄/► o flechas) ")
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(pal.warn))
        .style(Style::default().bg(pal.modal_bg).fg(pal.fg_primary));
    let inner = block.inner(area);
    frame.render_widget(block, area);

    let master_dev = app
        .master_device_idx
        .and_then(|i| app.audio_devices.get(i))
        .map(|s| s.as_str())
        .unwrap_or("Sistema (Default)");
    let cue_dev = app
        .cue_device_idx
        .and_then(|i| app.audio_devices.get(i))
        .map(|s| s.as_str())
        .unwrap_or("Sistema (Default)");

    let rows = vec![
        ("Dispositivo Master", master_dev.to_string()),
        ("Modo Preescucha (Cue)", app.cue_mode.label().to_string()),
        ("Dispositivo Audífonos", cue_dev.to_string()),
        (
            "Cue / Master Mix",
            format!("{}% Master", (app.cue_mix * 100.0).round() as i32),
        ),
        (
            "Volumen Audífonos",
            format!("{}%", (app.cue_vol * 100.0).round() as i32),
        ),
    ];

    let max_x = inner.x.saturating_add(inner.width);
    let pill = Style::default().fg(pal.pill_fg).bg(pal.pill_bg);
    for (i, (k, v)) in rows.into_iter().enumerate() {
        if i as u16 >= inner.height {
            break;
        }
        let y = inner.y + i as u16;
        let sel = i == app.audio_modal_row;
        let style = if sel {
            Style::default()
                .bg(pal.selected_bg)
                .fg(pal.fg_primary)
                .add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(pal.fg_secondary).bg(pal.modal_bg)
        };
        let mut x = inner.x;
        let mut spans = Vec::new();
        push_btn(
            hits,
            &mut spans,
            &mut x,
            y,
            max_x,
            format!("{}{}", if sel { "▸ " } else { "  " }, fit_width(k, 24)),
            style,
            Some(ClickAction::AudioModalRow(i, 0)),
        );
        push_btn(
            hits,
            &mut spans,
            &mut x,
            y,
            max_x,
            " ◄ ".into(),
            pill,
            Some(ClickAction::AudioModalRow(i, -1)),
        );
        push_btn(
            hits,
            &mut spans,
            &mut x,
            y,
            max_x,
            format!(" {:^20} ", truncate_width(&v, 20)),
            style,
            Some(ClickAction::AudioModalRow(i, 1)),
        );
        push_btn(
            hits,
            &mut spans,
            &mut x,
            y,
            max_x,
            " ► ".into(),
            pill,
            Some(ClickAction::AudioModalRow(i, 1)),
        );
        frame.render_widget(
            Paragraph::new(Line::from(spans)),
            Rect::new(inner.x, y, inner.width, 1),
        );
    }

    if inner.height >= 8 {
        let by = inner.y + 7;
        let mut x = inner.x + 2;
        let mut spans = Vec::new();
        push_btn(
            hits,
            &mut spans,
            &mut x,
            by,
            max_x,
            " ✓ Aplicar ".into(),
            Style::default()
                .fg(pal.fg_on_accent)
                .bg(pal.ok)
                .add_modifier(Modifier::BOLD),
            Some(ClickAction::AudioApply),
        );
        push_btn(hits, &mut spans, &mut x, by, max_x, "  ".into(), Style::default(), None);
        push_btn(
            hits,
            &mut spans,
            &mut x,
            by,
            max_x,
            " ✕ Cerrar ".into(),
            Style::default().fg(pal.pill_danger_fg).bg(pal.pill_danger_bg),
            Some(ClickAction::CloseModal),
        );
        frame.render_widget(
            Paragraph::new(Line::from(spans)),
            Rect::new(inner.x + 2, by, inner.width.saturating_sub(2), 1),
        );
    }
}

fn draw_midi_modal(
    frame: &mut Frame,
    app: &App,
    pal: &DjPalette,
    root: Rect,
    hits: &mut Vec<HitBox>,
) {
    let area = centered_rect(76, 18, root);
    hits.push(HitBox {
        rect: area,
        action: ClickAction::Noop,
    });
    frame.render_widget(Clear, area);
    let block = Block::default()
        .title(" MIDI Controller & Learn ")
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(pal.ok))
        .style(Style::default().bg(pal.modal_bg).fg(pal.fg_primary));
    let inner = block.inner(area);
    frame.render_widget(block, area);

    let sections = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(2),
            Constraint::Min(8),
            Constraint::Length(1),
        ])
        .split(inner);

    let port_name = app
        .midi
        .connected_name
        .as_deref()
        .unwrap_or("Desconectado");
    let learn_str = app
        .midi
        .learn_target
        .map(|t| format!("APRENDIENDO: {} — mueve un knob/botón…", t.label()))
        .unwrap_or_else(|| format!("Último MIDI: {}", app.midi.last_msg));

    let mut hx = sections[0].x;
    let hmax = sections[0].x.saturating_add(sections[0].width);
    let mut hspans = Vec::new();
    push_btn(
        hits,
        &mut hspans,
        &mut hx,
        sections[0].y,
        hmax,
        "Puerto: ".into(),
        Style::default().fg(pal.fg_muted),
        None,
    );
    push_btn(
        hits,
        &mut hspans,
        &mut hx,
        sections[0].y,
        hmax,
        format!("{} ", truncate_width(port_name, 26)),
        Style::default().fg(pal.ok).add_modifier(Modifier::BOLD),
        None,
    );
    push_btn(
        hits,
        &mut hspans,
        &mut hx,
        sections[0].y,
        hmax,
        " Cambiar Puerto ".into(),
        Style::default()
            .fg(pal.fg_on_accent)
            .bg(pal.ok)
            .add_modifier(Modifier::BOLD),
        Some(ClickAction::MidiCyclePort),
    );
    frame.render_widget(
        Paragraph::new(Line::from(hspans)),
        Rect::new(sections[0].x, sections[0].y, sections[0].width, 1),
    );
    frame.render_widget(
        Paragraph::new(learn_str).style(Style::default().fg(if app.midi.learn_target.is_some() {
            pal.warn
        } else {
            pal.fg_secondary
        })),
        Rect::new(sections[0].x, sections[0].y + 1, sections[0].width, 1),
    );

    let targets = MidiTarget::all();
    let visible = sections[1].height as usize;
    let sel = app.midi_target_idx.min(targets.len().saturating_sub(1));
    let start = if sel >= visible { sel + 1 - visible } else { 0 };
    let end = (start + visible).min(targets.len());
    let lmax = sections[1].x.saturating_add(sections[1].width);

    for (off, &t) in targets[start..end].iter().enumerate() {
        let idx = start + off;
        let is_sel = idx == sel;
        let y = sections[1].y + off as u16;
        let binding = app
            .midi
            .binding_for(t)
            .map(|b| format!("Ch{} {} #{}", b.channel + 1, b.kind.to_uppercase(), b.number))
            .unwrap_or_else(|| "—".to_string());
        let style = if is_sel {
            Style::default()
                .bg(pal.selected_bg)
                .fg(pal.fg_primary)
                .add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(pal.fg_secondary).bg(pal.modal_bg)
        };
        let mut x = sections[1].x;
        let mut spans = Vec::new();
        push_btn(
            hits,
            &mut spans,
            &mut x,
            y,
            lmax,
            format!(
                "{}{}{}",
                if is_sel { "▸ " } else { "  " },
                fit_width(t.label(), 22),
                fit_width(&binding, 16)
            ),
            style,
            Some(ClickAction::MidiArmLearn(idx)),
        );
        push_btn(
            hits,
            &mut spans,
            &mut x,
            y,
            lmax,
            " × ".into(),
            Style::default().fg(pal.pill_danger_fg).bg(pal.pill_danger_bg),
            Some(ClickAction::MidiClearTarget(idx)),
        );
        frame.render_widget(
            Paragraph::new(Line::from(spans)),
            Rect::new(sections[1].x, y, sections[1].width, 1),
        );
    }

    let mut bx = sections[2].x;
    let bmax = sections[2].x.saturating_add(sections[2].width);
    let mut bspans = Vec::new();
    push_btn(
        hits,
        &mut bspans,
        &mut bx,
        sections[2].y,
        bmax,
        format!("Puertos detectados: {}  ", app.midi_ports.len()),
        Style::default().fg(pal.fg_muted),
        None,
    );
    push_btn(
        hits,
        &mut bspans,
        &mut bx,
        sections[2].y,
        bmax,
        " ✕ Cerrar ".into(),
        Style::default().fg(pal.pill_danger_fg).bg(pal.pill_danger_bg),
        Some(ClickAction::CloseModal),
    );
    frame.render_widget(Paragraph::new(Line::from(bspans)), sections[2]);
}

fn draw_help_modal(frame: &mut Frame, pal: &DjPalette, root: Rect, hits: &mut Vec<HitBox>) {
    let area = centered_rect(76, 20, root);
    hits.push(HitBox {
        rect: area,
        action: ClickAction::Noop,
    });
    frame.render_widget(Clear, area);
    let block = Block::default()
        .title(" Atajos y Controles de Sequoia DJ ")
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(pal.deck_a))
        .style(Style::default().bg(pal.modal_bg).fg(pal.fg_primary));
    let inner = block.inner(area);
    frame.render_widget(block, area);

    let rows = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Min(1), Constraint::Length(1)])
        .split(inner);

    let lines = vec![
        Line::from("  DECK ACTIVO (clic en deck o Tab para alternar A / B)"),
        Line::from("    Space        Play / Pause          1 2 3 4    Hot Cues ($: borrar)"),
        Line::from("    [ / ]        Tempo ±0.5%           { / }      Pitch bend (nudge)"),
        Line::from("    0            Reset Tempo (0%)      s          Sync BPM al otro deck"),
        Line::from("    l            Auto-Loop             , / .      Loop ÷2 / ×2"),
        Line::from("    < / >        Beat Jump ±4          t / T      Tap Tempo / ×2÷2 BPM"),
        Line::from("    c            Cue PFL (audífonos)   - / =      Volumen deck activo"),
        Line::from("    f / g        Filtro LPF / HPF      r          Reset EQ + Filtro"),
        Line::from("    h/H  j/J     High / Mid EQ (±2dB)  k/K        Low EQ (±2dB)"),
        Line::from("    !  @  #      Kill High / Mid / Low (deck activo)"),
        Line::from(""),
        Line::from("  MIXER, MOUSE & BROWSER"),
        Line::from("    ← / →        Crossfader A ↔ B      _ / +      Volumen Master"),
        Line::from("    Arrastrar    Crossfader, Volúmenes, Filtros y Barra Overview"),
        Line::from("    Rueda        Scroll en lista de pistas / doble-clic carga"),
        Line::from("    /            Buscar en YouTube     O / M      Audio / MIDI   Q  Salir"),
    ];
    frame.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), rows[0]);

    let mut x = rows[1].x;
    let max_x = rows[1].x.saturating_add(rows[1].width);
    let mut spans = Vec::new();
    push_btn(
        hits,
        &mut spans,
        &mut x,
        rows[1].y,
        max_x,
        " ✕ Cerrar ".into(),
        Style::default().fg(pal.pill_danger_fg).bg(pal.pill_danger_bg),
        Some(ClickAction::CloseModal),
    );
    frame.render_widget(Paragraph::new(Line::from(spans)), rows[1]);
}

/// Truncate string to at most `max_cols` terminal display columns.
pub fn truncate_width(s: &str, max_cols: usize) -> String {
    if max_cols == 0 {
        return String::new();
    }
    let total = s.width();
    if total <= max_cols {
        return s.to_string();
    }
    let target = max_cols.saturating_sub(1);
    let mut out = String::new();
    let mut used = 0usize;
    for ch in s.chars() {
        let cw = ch.width().unwrap_or(0);
        if used + cw > target {
            break;
        }
        out.push(ch);
        used += cw;
    }
    out.push('…');
    out
}

/// Truncate and right-pad with spaces to an exact terminal column width.
pub fn fit_width(s: &str, cols: usize) -> String {
    if cols == 0 {
        return String::new();
    }
    let mut out = truncate_width(s, cols);
    let w = out.width();
    if w < cols {
        out.push_str(&" ".repeat(cols - w));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_hit_fraction_bounds() {
        let r = Rect::new(10, 5, 11, 1);
        assert!((hit_fraction(r, 10) - 0.0).abs() < 1e-6);
        assert!((hit_fraction(r, 15) - 0.5).abs() < 1e-6);
        assert!((hit_fraction(r, 20) - 1.0).abs() < 1e-6);
        assert!((hit_fraction(r, 25) - 1.0).abs() < 1e-6);
        assert!((hit_fraction(r, 0) - 0.0).abs() < 1e-6);
        assert!((hit_fraction(Rect::new(0, 0, 1, 1), 0) - 0.5).abs() < 1e-6);
    }

    #[test]
    fn test_find_hit_topmost_wins() {
        let boxes = vec![
            HitBox {
                rect: Rect::new(0, 0, 20, 10),
                action: ClickAction::FocusDeck(0),
            },
            HitBox {
                rect: Rect::new(5, 2, 6, 1),
                action: ClickAction::TogglePlay(0),
            },
        ];
        assert_eq!(find_hit(&boxes, 7, 2).map(|h| h.action), Some(ClickAction::TogglePlay(0)));
        assert_eq!(find_hit(&boxes, 1, 1).map(|h| h.action), Some(ClickAction::FocusDeck(0)));
        assert_eq!(find_hit(&boxes, 25, 25), None);
    }

    #[test]
    fn test_fit_width_fullwidth_chars() {
        let s = "Do I Wanna Know？｜Official";
        let fitted = fit_width(s, 20);
        assert_eq!(fitted.width(), 20);
        let padded = fit_width("Hi？", 10);
        assert_eq!(padded.width(), 10);
        let short = fit_width("A", 5);
        assert_eq!(short.width(), 5);
        assert_eq!(short, "A    ");
    }
}
