use rustfft::{num_complex::Complex, Fft, FftPlanner};
use std::f32::consts::{FRAC_PI_2, PI};
use std::sync::Arc;

#[allow(dead_code)]
pub const FFT_SAMPLE_RATE: usize = 48000;
pub const FFT_CHUNK_FRAMES: usize = 1600;
pub const NUM_BANDS: usize = 12;

pub const BAND_BINS: [(usize, usize); NUM_BANDS] = [
    (1, 2),
    (2, 3),
    (3, 5),
    (5, 8),
    (8, 12),
    (12, 18),
    (18, 27),
    (27, 42),
    (42, 68),
    (68, 115),
    (115, 200),
    (200, 360),
];

const EQ_KILL_DB: f32 = -42.0;

#[inline]
fn round3(v: f64) -> f64 {
    (v * 1000.0).round() / 1000.0
}

#[derive(Debug, Clone, Copy)]
pub struct Biquad {
    b0: f32,
    b1: f32,
    b2: f32,
    a1: f32,
    a2: f32,
    z1_l: f32,
    z2_l: f32,
    z1_r: f32,
    z2_r: f32,
}

impl Biquad {
    pub fn bypass() -> Self {
        Self {
            b0: 1.0,
            b1: 0.0,
            b2: 0.0,
            a1: 0.0,
            a2: 0.0,
            z1_l: 0.0,
            z2_l: 0.0,
            z1_r: 0.0,
            z2_r: 0.0,
        }
    }

    pub fn set_coeffs(&mut self, b0: f32, b1: f32, b2: f32, a1: f32, a2: f32) {
        self.b0 = b0;
        self.b1 = b1;
        self.b2 = b2;
        self.a1 = a1;
        self.a2 = a2;
    }

    pub fn copy_coeffs_from(&mut self, other: &Biquad) {
        self.set_coeffs(other.b0, other.b1, other.b2, other.a1, other.a2);
    }

    pub fn reset(&mut self) {
        self.z1_l = 0.0;
        self.z2_l = 0.0;
        self.z1_r = 0.0;
        self.z2_r = 0.0;
    }

    pub fn low_shelf(sr: f32, freq: f32, gain_db: f32) -> Self {
        let mut f = Self::bypass();
        if gain_db.abs() < 0.05 {
            return f;
        }
        let a = 10.0_f32.powf(gain_db / 40.0);
        let w0 = 2.0 * PI * (freq.clamp(20.0, sr * 0.45)) / sr;
        let cos_w = w0.cos();
        let sin_w = w0.sin();
        let sqrt_a = a.sqrt();
        // Shelf slope S = 1.0 -> alpha = sin_w / sqrt(2)
        let alpha = sin_w * 0.5 * 2.0_f32.sqrt();
        let two_sqrt_a_alpha = 2.0 * sqrt_a * alpha;

        let b0 = a * ((a + 1.0) - (a - 1.0) * cos_w + two_sqrt_a_alpha);
        let b1 = 2.0 * a * ((a - 1.0) - (a + 1.0) * cos_w);
        let b2 = a * ((a + 1.0) - (a - 1.0) * cos_w - two_sqrt_a_alpha);
        let a0 = (a + 1.0) + (a - 1.0) * cos_w + two_sqrt_a_alpha;
        let a1 = -2.0 * ((a - 1.0) + (a + 1.0) * cos_w);
        let a2 = (a + 1.0) + (a - 1.0) * cos_w - two_sqrt_a_alpha;
        let inv = 1.0 / a0;
        f.set_coeffs(b0 * inv, b1 * inv, b2 * inv, a1 * inv, a2 * inv);
        f
    }

    pub fn peaking(sr: f32, freq: f32, q: f32, gain_db: f32) -> Self {
        let mut f = Self::bypass();
        if gain_db.abs() < 0.05 {
            return f;
        }
        let a = 10.0_f32.powf(gain_db / 40.0);
        let w0 = 2.0 * PI * (freq.clamp(20.0, sr * 0.45)) / sr;
        let cos_w = w0.cos();
        let alpha = w0.sin() / (2.0 * q.max(0.1));

        let b0 = 1.0 + alpha * a;
        let b1 = -2.0 * cos_w;
        let b2 = 1.0 - alpha * a;
        let a0 = 1.0 + alpha / a;
        let a1 = -2.0 * cos_w;
        let a2 = 1.0 - alpha / a;
        let inv = 1.0 / a0;
        f.set_coeffs(b0 * inv, b1 * inv, b2 * inv, a1 * inv, a2 * inv);
        f
    }

    pub fn high_shelf(sr: f32, freq: f32, gain_db: f32) -> Self {
        let mut f = Self::bypass();
        if gain_db.abs() < 0.05 {
            return f;
        }
        let a = 10.0_f32.powf(gain_db / 40.0);
        let w0 = 2.0 * PI * (freq.clamp(20.0, sr * 0.45)) / sr;
        let cos_w = w0.cos();
        let sin_w = w0.sin();
        let sqrt_a = a.sqrt();
        let alpha = sin_w * 0.5 * 2.0_f32.sqrt();
        let two_sqrt_a_alpha = 2.0 * sqrt_a * alpha;

        let b0 = a * ((a + 1.0) + (a - 1.0) * cos_w + two_sqrt_a_alpha);
        let b1 = -2.0 * a * ((a - 1.0) + (a + 1.0) * cos_w);
        let b2 = a * ((a + 1.0) + (a - 1.0) * cos_w - two_sqrt_a_alpha);
        let a0 = (a + 1.0) - (a - 1.0) * cos_w + two_sqrt_a_alpha;
        let a1 = 2.0 * ((a - 1.0) - (a + 1.0) * cos_w);
        let a2 = (a + 1.0) - (a - 1.0) * cos_w - two_sqrt_a_alpha;
        let inv = 1.0 / a0;
        f.set_coeffs(b0 * inv, b1 * inv, b2 * inv, a1 * inv, a2 * inv);
        f
    }

    pub fn low_pass(sr: f32, cutoff_hz: f32, q: f32) -> Self {
        let mut f = Self::bypass();
        let w0 = 2.0 * PI * (cutoff_hz.clamp(25.0, sr * 0.45)) / sr;
        let cos_w = w0.cos();
        let alpha = w0.sin() / (2.0 * q.max(0.1));

        let b0 = (1.0 - cos_w) * 0.5;
        let b1 = 1.0 - cos_w;
        let b2 = b0;
        let a0 = 1.0 + alpha;
        let a1 = -2.0 * cos_w;
        let a2 = 1.0 - alpha;
        let inv = 1.0 / a0;
        f.set_coeffs(b0 * inv, b1 * inv, b2 * inv, a1 * inv, a2 * inv);
        f
    }

    pub fn high_pass(sr: f32, cutoff_hz: f32, q: f32) -> Self {
        let mut f = Self::bypass();
        let w0 = 2.0 * PI * (cutoff_hz.clamp(20.0, sr * 0.45)) / sr;
        let cos_w = w0.cos();
        let alpha = w0.sin() / (2.0 * q.max(0.1));

        let b0 = (1.0 + cos_w) * 0.5;
        let b1 = -(1.0 + cos_w);
        let b2 = b0;
        let a0 = 1.0 + alpha;
        let a1 = -2.0 * cos_w;
        let a2 = 1.0 - alpha;
        let inv = 1.0 / a0;
        f.set_coeffs(b0 * inv, b1 * inv, b2 * inv, a1 * inv, a2 * inv);
        f
    }

    #[inline]
    pub fn process_stereo(&mut self, l: f32, r: f32) -> (f32, f32) {
        let yl = self.b0 * l + self.z1_l;
        self.z1_l = self.b1 * l - self.a1 * yl + self.z2_l;
        self.z2_l = self.b2 * l - self.a2 * yl;

        let yr = self.b0 * r + self.z1_r;
        self.z1_r = self.b1 * r - self.a1 * yr + self.z2_r;
        self.z2_r = self.b2 * r - self.a2 * yr;

        (yl, yr)
    }
}

pub struct DeckDsp {
    pub low_db: f32,
    pub mid_db: f32,
    pub high_db: f32,
    pub kill_low: bool,
    pub kill_mid: bool,
    pub kill_high: bool,
    pub filter: f32, // -1.0 (LPF) .. 0.0 (bypass) .. +1.0 (HPF)
    sample_rate: f32,
    dirty: bool,
    low: Biquad,
    mid: Biquad,
    high: Biquad,
    combo: Biquad,
}

impl DeckDsp {
    pub fn new(sample_rate: f32) -> Self {
        Self {
            low_db: 0.0,
            mid_db: 0.0,
            high_db: 0.0,
            kill_low: false,
            kill_mid: false,
            kill_high: false,
            filter: 0.0,
            sample_rate: sample_rate.max(8000.0),
            dirty: true,
            low: Biquad::bypass(),
            mid: Biquad::bypass(),
            high: Biquad::bypass(),
            combo: Biquad::bypass(),
        }
    }

    pub fn set_sample_rate(&mut self, sr: f32) {
        let sr = sr.max(8000.0);
        if (self.sample_rate - sr).abs() > 1.0 {
            self.sample_rate = sr;
            self.dirty = true;
        }
    }

    pub fn set_low_db(&mut self, db: f32) {
        let v = db.clamp(-24.0, 12.0);
        if (self.low_db - v).abs() > 0.01 {
            self.low_db = v;
            self.dirty = true;
        }
    }

    pub fn set_mid_db(&mut self, db: f32) {
        let v = db.clamp(-24.0, 12.0);
        if (self.mid_db - v).abs() > 0.01 {
            self.mid_db = v;
            self.dirty = true;
        }
    }

    pub fn set_high_db(&mut self, db: f32) {
        let v = db.clamp(-24.0, 12.0);
        if (self.high_db - v).abs() > 0.01 {
            self.high_db = v;
            self.dirty = true;
        }
    }

    pub fn toggle_kill_low(&mut self) {
        self.kill_low = !self.kill_low;
        self.dirty = true;
    }

    pub fn toggle_kill_mid(&mut self) {
        self.kill_mid = !self.kill_mid;
        self.dirty = true;
    }

    pub fn toggle_kill_high(&mut self) {
        self.kill_high = !self.kill_high;
        self.dirty = true;
    }

    pub fn set_filter(&mut self, f: f32) {
        let v = f.clamp(-1.0, 1.0);
        if (self.filter - v).abs() > 0.001 {
            self.filter = v;
            self.dirty = true;
        }
    }

    pub fn reset_eq(&mut self) {
        self.low_db = 0.0;
        self.mid_db = 0.0;
        self.high_db = 0.0;
        self.kill_low = false;
        self.kill_mid = false;
        self.kill_high = false;
        self.filter = 0.0;
        self.dirty = true;
    }

    pub fn reset_state(&mut self) {
        self.low.reset();
        self.mid.reset();
        self.high.reset();
        self.combo.reset();
    }

    fn update_coeffs(&mut self) {
        let sr = self.sample_rate;
        let lg = if self.kill_low { EQ_KILL_DB } else { self.low_db };
        let mg = if self.kill_mid { EQ_KILL_DB } else { self.mid_db };
        let hg = if self.kill_high { EQ_KILL_DB } else { self.high_db };
        self.low.copy_coeffs_from(&Biquad::low_shelf(sr, 250.0, lg));
        self.mid.copy_coeffs_from(&Biquad::peaking(sr, 1000.0, 0.7, mg));
        self.high.copy_coeffs_from(&Biquad::high_shelf(sr, 4000.0, hg));

        if self.filter.abs() < 0.02 {
            self.combo.copy_coeffs_from(&Biquad::bypass());
        } else if self.filter < 0.0 {
            // LPF log sweep: 18000 Hz at -0.02 -> 120 Hz at -1.0
            let t = ((-self.filter - 0.02) / 0.98).clamp(0.0, 1.0);
            let cutoff = 18000.0_f32 * (120.0_f32 / 18000.0_f32).powf(t);
            self.combo.copy_coeffs_from(&Biquad::low_pass(sr, cutoff, 1.4));
        } else {
            // HPF log sweep: 40 Hz at +0.02 -> 8000 Hz at +1.0
            let t = ((self.filter - 0.02) / 0.98).clamp(0.0, 1.0);
            let cutoff = 40.0_f32 * (8000.0_f32 / 40.0_f32).powf(t);
            self.combo.copy_coeffs_from(&Biquad::high_pass(sr, cutoff, 1.4));
        }
        self.dirty = false;
    }

    #[inline]
    pub fn process_stereo(&mut self, l: f32, r: f32) -> (f32, f32) {
        if self.dirty {
            self.update_coeffs();
        }
        let (l, r) = self.low.process_stereo(l, r);
        let (l, r) = self.mid.process_stereo(l, r);
        let (l, r) = self.high.process_stereo(l, r);
        self.combo.process_stereo(l, r)
    }
}

/// Equal-power DJ crossfader curve: -1.0 = full Deck A, 0.0 = blended center, +1.0 = full Deck B.
#[inline]
pub fn crossfader_gains(xfade: f32) -> (f32, f32) {
    let t = (xfade.clamp(-1.0, 1.0) + 1.0) * 0.5;
    let angle = t * FRAC_PI_2;
    (angle.cos(), angle.sin())
}

/// Gentle soft clipper starting above 0.92 to avoid harsh digital clipping on summed decks.
#[inline]
pub fn soft_limit(x: f32) -> f32 {
    const THRESH: f32 = 0.92;
    const HEADROOM: f32 = 1.0 - THRESH;
    let ax = x.abs();
    if ax <= THRESH {
        x
    } else {
        let compressed = (THRESH + HEADROOM * ((ax - THRESH) / HEADROOM).tanh()).min(0.9999);
        compressed.copysign(x)
    }
}

/// 12-band FFT analyzer matching `sequoia-yt/src/fft.rs` for seamless widget visualization.
pub struct MasterFftAnalyzer {
    peaks: [f64; NUM_BANDS],
    hann: Vec<f32>,
    window_scale: f64,
    fft: Arc<dyn Fft<f32>>,
    buf: Vec<Complex<f32>>,
    scratch: Vec<Complex<f32>>,
}

impl MasterFftAnalyzer {
    pub fn new() -> Self {
        let mut planner = FftPlanner::<f32>::new();
        let fft = planner.plan_fft_forward(FFT_CHUNK_FRAMES);
        let scratch = vec![Complex::new(0.0, 0.0); fft.get_inplace_scratch_len()];
        let hann: Vec<f32> = (0..FFT_CHUNK_FRAMES)
            .map(|i| 0.5 * (1.0 - (2.0 * PI * i as f32 / (FFT_CHUNK_FRAMES - 1) as f32).cos()))
            .collect();
        let sum_w: f64 = hann.iter().map(|&w| w as f64).sum();
        Self {
            peaks: [0.08; NUM_BANDS],
            hann,
            window_scale: 2.0 / sum_w,
            fft,
            buf: vec![Complex::new(0.0, 0.0); FFT_CHUNK_FRAMES],
            scratch,
        }
    }

    pub fn analyze_mono(&mut self, samples: &[f32]) -> ([f64; NUM_BANDS], f64, f64, f64, f64) {
        let n = samples.len().min(FFT_CHUNK_FRAMES);
        if n == 0 {
            return ([0.0; NUM_BANDS], 0.0, 0.0, 0.0, 0.0);
        }

        let mut sq_sum = 0.0_f64;
        for f in 0..FFT_CHUNK_FRAMES {
            let s = if f < n { samples[f] } else { 0.0 };
            sq_sum += (s as f64) * (s as f64);
            self.buf[f] = Complex::new(s * self.hann[f], 0.0);
        }

        let rms = (sq_sum / n as f64).sqrt();
        if rms < 1e-4 {
            for p in &mut self.peaks {
                *p = (*p * 0.992).max(0.08);
            }
            return ([0.0; NUM_BANDS], 0.0, 0.0, 0.0, 0.0);
        }

        self.fft.process_with_scratch(&mut self.buf, &mut self.scratch);
        let mut bands = [0.0_f64; NUM_BANDS];
        for (i, &(lo, hi)) in BAND_BINS.iter().enumerate() {
            let raw_val = if hi > lo {
                let mut acc = 0.0_f64;
                for k in lo..hi {
                    let c = self.buf[k];
                    acc += (c.re as f64).hypot(c.im as f64) * self.window_scale;
                }
                acc / (hi - lo) as f64
            } else {
                let c = self.buf[lo];
                (c.re as f64).hypot(c.im as f64) * self.window_scale
            };
            let tilt = 1.0 + (i as f64 / (NUM_BANDS - 1) as f64) * 1.45;
            let tilted = raw_val * tilt;
            let peak = (self.peaks[i] * 0.992).max(tilted).max(0.08);
            self.peaks[i] = peak;
            let norm = (tilted / peak).clamp(0.0, 1.0);
            bands[i] = round3(norm.powf(0.78));
        }

        let bass = round3((bands[0] + bands[1] + bands[2]) / 3.0);
        let mid = round3((bands[3] + bands[4] + bands[5] + bands[6] + bands[7]) / 5.0);
        let treble = round3((bands[8] + bands[9] + bands[10] + bands[11]) / 4.0);
        let rms_norm = (rms * 3.8).min(1.0);
        let energy = round3((0.45 * bass + 0.25 * mid + 0.1 * treble + 0.2 * rms_norm).min(1.0));
        (bands, bass, mid, treble, energy)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rms_after_dsp(dsp: &mut DeckDsp, freq: f32, sr: f32) -> f32 {
        let total = 4800;
        let skip = 1200;
        let mut sum_sq = 0.0_f32;
        for i in 0..total {
            let x = (2.0 * PI * freq * i as f32 / sr).sin();
            let (y, _) = dsp.process_stereo(x, x);
            if i >= skip {
                sum_sq += y * y;
            }
        }
        (sum_sq / (total - skip) as f32).sqrt()
    }

    #[test]
    fn test_eq_bypass_passthrough() {
        let mut dsp = DeckDsp::new(48000.0);
        for i in 0..256 {
            let x = (i as f32 * 0.13).sin();
            let (yl, yr) = dsp.process_stereo(x, -x);
            assert!((yl - x).abs() < 1e-5, "left mismatch: {} vs {}", yl, x);
            assert!((yr + x).abs() < 1e-5, "right mismatch: {} vs {}", yr, -x);
        }
    }

    #[test]
    fn test_low_kill_attenuates_bass_keeps_treble() {
        let mut dsp = DeckDsp::new(48000.0);
        dsp.toggle_kill_low();
        let bass_rms = rms_after_dsp(&mut dsp, 100.0, 48000.0);
        dsp.reset_state();
        let treble_rms = rms_after_dsp(&mut dsp, 3000.0, 48000.0);
        assert!(bass_rms < 0.08, "expected low kill to attenuate 100 Hz, got {}", bass_rms);
        assert!(treble_rms > 0.55, "expected 3 kHz to pass through, got {}", treble_rms);
    }

    #[test]
    fn test_lpf_attenuates_high_frequencies() {
        let mut dsp = DeckDsp::new(48000.0);
        dsp.set_filter(-0.95);
        let low_rms = rms_after_dsp(&mut dsp, 100.0, 48000.0);
        dsp.reset_state();
        let high_rms = rms_after_dsp(&mut dsp, 8000.0, 48000.0);
        assert!(low_rms > 0.5, "expected 100 Hz to pass LPF, got {}", low_rms);
        assert!(high_rms < 0.05, "expected LPF to cut 8 kHz, got {}", high_rms);
    }

    #[test]
    fn test_crossfader_endpoints_and_center() {
        let (a0, b0) = crossfader_gains(-1.0);
        assert!((a0 - 1.0).abs() < 1e-5 && b0.abs() < 1e-5);
        let (a1, b1) = crossfader_gains(1.0);
        assert!(a1.abs() < 1e-5 && (b1 - 1.0).abs() < 1e-5);
        let (ac, bc) = crossfader_gains(0.0);
        assert!((ac - bc).abs() < 1e-5);
        assert!((ac * ac + bc * bc - 1.0).abs() < 1e-5);
    }

    #[test]
    fn test_soft_limit_bounds() {
        assert!((soft_limit(0.5) - 0.5).abs() < 1e-6);
        assert!(soft_limit(3.0) < 1.0 && soft_limit(3.0) > 0.92);
        assert!(soft_limit(-3.0) > -1.0 && soft_limit(-3.0) < -0.92);
    }
}
