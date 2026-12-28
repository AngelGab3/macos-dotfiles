use crate::analysis::TrackBuffer;
use crate::dsp::DeckDsp;
use std::collections::VecDeque;
use std::sync::Arc;
use std::time::Instant;

pub const LOOP_SIZES: [f64; 4] = [1.0, 2.0, 4.0, 8.0];

pub struct DeckState {
    pub track: Option<Arc<TrackBuffer>>,
    pub loading_label: Option<String>,
    pub playing: bool,
    /// Playhead position in track frames.
    pub playhead: f64,
    /// Tempo multiplier (0.84 ..= 1.16, i.e. ±16%).
    pub tempo: f64,
    /// Temporary pitch-bend multiplier that decays back to 1.0 automatically.
    pub nudge: f64,
    pub volume: f32,
    pub cue_enabled: bool,
    pub hot_cues: [Option<f64>; 4],
    pub loop_active: bool,
    pub loop_beats: f64,
    pub loop_start: f64,
    pub loop_end: f64,
    pub dsp: DeckDsp,
    pub vu_l: f32,
    pub vu_r: f32,
    pub tap_times: VecDeque<Instant>,
    pub manual_bpm: Option<f64>,
}

impl DeckState {
    pub fn new(sample_rate: f32) -> Self {
        Self {
            track: None,
            loading_label: None,
            playing: false,
            playhead: 0.0,
            tempo: 1.0,
            nudge: 1.0,
            volume: 0.85,
            cue_enabled: false,
            hot_cues: [None; 4],
            loop_active: false,
            loop_beats: 4.0,
            loop_start: 0.0,
            loop_end: 0.0,
            dsp: DeckDsp::new(sample_rate),
            vu_l: 0.0,
            vu_r: 0.0,
            tap_times: VecDeque::with_capacity(8),
            manual_bpm: None,
        }
    }

    pub fn load_track(&mut self, track: Arc<TrackBuffer>) {
        self.track = Some(track);
        self.loading_label = None;
        self.playing = false;
        self.playhead = 0.0;
        self.tempo = 1.0;
        self.nudge = 1.0;
        self.hot_cues = [None; 4];
        self.loop_active = false;
        self.loop_start = 0.0;
        self.loop_end = 0.0;
        self.manual_bpm = None;
        self.tap_times.clear();
        self.dsp.reset_state();
        self.vu_l = 0.0;
        self.vu_r = 0.0;
    }

    pub fn base_bpm(&self) -> f64 {
        if let Some(m) = self.manual_bpm {
            return m;
        }
        self.track.as_ref().map(|t| t.bpm).unwrap_or(120.0)
    }

    pub fn effective_bpm(&self) -> f64 {
        self.base_bpm() * self.tempo
    }

    pub fn playhead_sec(&self) -> f64 {
        let sr = self
            .track
            .as_ref()
            .map(|t| t.sample_rate as f64)
            .unwrap_or(48000.0);
        self.playhead / sr
    }

    pub fn duration_sec(&self) -> f64 {
        self.track.as_ref().map(|t| t.duration_sec).unwrap_or(0.0)
    }

    pub fn toggle_play(&mut self) {
        if let Some(ref t) = self.track {
            if self.playhead >= t.total_frames.saturating_sub(1) as f64 {
                self.playhead = 0.0;
            }
            self.playing = !self.playing;
        }
    }

    pub fn seek_seconds(&mut self, delta: f64) {
        if let Some(ref t) = self.track {
            let max_f = t.total_frames.saturating_sub(1) as f64;
            let sr = t.sample_rate as f64;
            self.playhead = (self.playhead + delta * sr).clamp(0.0, max_f);
            self.dsp.reset_state();
        }
    }

    pub fn beat_jump(&mut self, beats: f64) {
        let beat_sec = 60.0 / self.base_bpm().max(40.0);
        self.seek_seconds(beats * beat_sec);
    }

    pub fn trigger_hot_cue(&mut self, slot: usize) {
        if slot >= 4 || self.track.is_none() {
            return;
        }
        if let Some(pos) = self.hot_cues[slot] {
            let max_f = self
                .track
                .as_ref()
                .map(|t| t.total_frames.saturating_sub(1) as f64)
                .unwrap_or(0.0);
            self.playhead = pos.clamp(0.0, max_f);
            self.dsp.reset_state();
        } else {
            self.hot_cues[slot] = Some(self.playhead);
        }
    }

    pub fn clear_hot_cue(&mut self, slot: usize) {
        if slot < 4 {
            self.hot_cues[slot] = None;
        }
    }

    pub fn toggle_loop(&mut self) {
        if self.loop_active {
            self.loop_active = false;
            return;
        }
        let Some(ref t) = self.track else {
            return;
        };
        let beat_frames = (60.0 / self.base_bpm().max(40.0)) * t.sample_rate as f64;
        let len = (self.loop_beats * beat_frames).max(512.0);
        let max_f = t.total_frames.saturating_sub(1) as f64;
        let start = self.playhead.clamp(0.0, max_f);
        let end = (start + len).min(max_f);
        if end > start + 256.0 {
            self.loop_start = start;
            self.loop_end = end;
            self.loop_active = true;
        }
    }

    pub fn halve_loop(&mut self) {
        if let Some(idx) = LOOP_SIZES.iter().position(|&b| (b - self.loop_beats).abs() < 0.1) {
            self.loop_beats = LOOP_SIZES[idx.saturating_sub(1)];
        } else {
            self.loop_beats = 2.0;
        }
        if self.loop_active {
            self.update_active_loop_len();
        }
    }

    pub fn double_loop(&mut self) {
        if let Some(idx) = LOOP_SIZES.iter().position(|&b| (b - self.loop_beats).abs() < 0.1) {
            let next = (idx + 1).min(LOOP_SIZES.len() - 1);
            self.loop_beats = LOOP_SIZES[next];
        } else {
            self.loop_beats = 4.0;
        }
        if self.loop_active {
            self.update_active_loop_len();
        }
    }

    fn update_active_loop_len(&mut self) {
        let Some(ref t) = self.track else {
            return;
        };
        let beat_frames = (60.0 / self.base_bpm().max(40.0)) * t.sample_rate as f64;
        let max_f = t.total_frames.saturating_sub(1) as f64;
        self.loop_end = (self.loop_start + self.loop_beats * beat_frames).min(max_f);
        if self.playhead >= self.loop_end {
            self.playhead = self.loop_start;
        }
    }

    pub fn adjust_tempo(&mut self, delta: f64) {
        self.tempo = (self.tempo + delta).clamp(0.84, 1.16);
    }

    pub fn set_tempo(&mut self, val: f64) {
        self.tempo = val.clamp(0.84, 1.16);
    }

    /// Match this deck's effective BPM to `target_effective_bpm` (checking half/double time).
    pub fn sync_to_bpm(&mut self, target_effective_bpm: f64) {
        let my_bpm = self.base_bpm();
        if my_bpm <= 10.0 || target_effective_bpm <= 10.0 {
            return;
        }
        let candidates = [
            target_effective_bpm / my_bpm,
            (target_effective_bpm * 2.0) / my_bpm,
            (target_effective_bpm * 0.5) / my_bpm,
        ];
        let best = candidates
            .into_iter()
            .min_by(|a, b| (a - 1.0).abs().partial_cmp(&(b - 1.0).abs()).unwrap())
            .unwrap_or(1.0);
        self.tempo = best.clamp(0.84, 1.16);
    }

    pub fn tap_tempo(&mut self) {
        let now = Instant::now();
        if let Some(&last) = self.tap_times.back() {
            if now.duration_since(last).as_secs_f64() > 2.5 {
                self.tap_times.clear();
            }
        }
        self.tap_times.push_back(now);
        while self.tap_times.len() > 8 {
            self.tap_times.pop_front();
        }
        if self.tap_times.len() >= 2 {
            let mut total = 0.0_f64;
            for i in 1..self.tap_times.len() {
                total += self.tap_times[i]
                    .duration_since(self.tap_times[i - 1])
                    .as_secs_f64();
            }
            let avg = total / (self.tap_times.len() - 1) as f64;
            if avg > 0.25 && avg < 1.2 {
                let bpm = (60.0 / avg * 10.0).round() / 10.0;
                self.manual_bpm = Some(bpm.clamp(50.0, 220.0));
            }
        }
    }

    pub fn double_or_half_bpm(&mut self) {
        let cur = self.base_bpm();
        let next = if cur < 100.0 { cur * 2.0 } else { cur * 0.5 };
        self.manual_bpm = Some((next * 10.0).round() / 10.0);
    }

    /// Render a single stereo frame at `output_sr`, applying linear resampling, loop wrap, EQ & volume.
    #[inline]
    pub fn render_frame(&mut self, output_sr: f32) -> (f32, f32) {
        // Always decay VU meters smoothly
        self.vu_l *= 0.9992;
        self.vu_r *= 0.9992;

        // Smoothly pull pitch-bend nudge back to neutral
        self.nudge += (1.0 - self.nudge) * 0.0012;
        if (self.nudge - 1.0).abs() < 0.0001 {
            self.nudge = 1.0;
        }

        if !self.playing {
            return (0.0, 0.0);
        }

        let Some(ref track) = self.track else {
            self.playing = false;
            return (0.0, 0.0);
        };

        let total = track.total_frames;
        if total < 2 {
            self.playing = false;
            return (0.0, 0.0);
        }

        let idx = self.playhead as usize;
        if idx >= total - 1 {
            if self.loop_active && self.loop_end > self.loop_start {
                self.playhead = self.loop_start;
            } else {
                self.playing = false;
                return (0.0, 0.0);
            }
        }

        let i0 = (self.playhead as usize).min(total - 2);
        let frac = (self.playhead - i0 as f64) as f32;
        let off0 = i0 * 2;
        let off1 = off0 + 2;

        let l0 = track.samples[off0] as f32 * (1.0 / 32768.0);
        let r0 = track.samples[off0 + 1] as f32 * (1.0 / 32768.0);
        let l1 = track.samples[off1] as f32 * (1.0 / 32768.0);
        let r1 = track.samples[off1 + 1] as f32 * (1.0 / 32768.0);

        let raw_l = l0 + (l1 - l0) * frac;
        let raw_r = r0 + (r1 - r0) * frac;

        // Advance playhead
        let step = (track.sample_rate as f64 / output_sr.max(8000.0) as f64)
            * self.tempo
            * self.nudge;
        self.playhead += step;

        if self.loop_active && self.loop_end > self.loop_start + 64.0 && self.playhead >= self.loop_end {
            let loop_len = self.loop_end - self.loop_start;
            self.playhead = self.loop_start + (self.playhead - self.loop_start).rem_euclid(loop_len);
        } else if self.playhead >= (total - 1) as f64 {
            self.playhead = (total - 1) as f64;
            self.playing = false;
        }

        self.dsp.set_sample_rate(output_sr);
        let (fl, fr) = self.dsp.process_stereo(raw_l, raw_r);
        let out_l = fl * self.volume;
        let out_r = fr * self.volume;

        let al = out_l.abs();
        let ar = out_r.abs();
        if al > self.vu_l {
            self.vu_l = al.min(1.5);
        }
        if ar > self.vu_r {
            self.vu_r = ar.min(1.5);
        }

        (out_l, out_r)
    }
}
