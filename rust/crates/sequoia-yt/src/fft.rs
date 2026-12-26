use rustfft::{num_complex::Complex, Fft, FftPlanner};
use std::f32::consts::PI;
use std::sync::Arc;

pub const SAMPLE_RATE: usize = 48000;
pub const CHANNELS: usize = 2;
pub const CHUNK_FRAMES: usize = 1600; // 33.33ms -> 30 Hz (native Opus 48 kHz)
pub const CHUNK_BYTES: usize = CHUNK_FRAMES * CHANNELS * 2; // s16le stereo = 6400 bytes
pub const CHUNK_DURATION: f64 = CHUNK_FRAMES as f64 / SAMPLE_RATE as f64;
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

fn round3(v: f64) -> f64 {
    (v * 1000.0).round() / 1000.0
}

pub struct BandAnalyzer {
    peaks: [f64; NUM_BANDS],
    hann: Vec<f32>,
    window_scale: f64,
    fft: Arc<dyn Fft<f32>>,
    buf: Vec<Complex<f32>>,
    scratch: Vec<Complex<f32>>,
}

impl BandAnalyzer {
    pub fn new() -> Self {
        let mut planner = FftPlanner::<f32>::new();
        let fft = planner.plan_fft_forward(CHUNK_FRAMES);
        let scratch = vec![Complex::new(0.0, 0.0); fft.get_inplace_scratch_len()];
        let hann: Vec<f32> = (0..CHUNK_FRAMES)
            .map(|i| 0.5 * (1.0 - (2.0 * PI * i as f32 / (CHUNK_FRAMES - 1) as f32).cos()))
            .collect();
        let sum_w: f64 = hann.iter().map(|&w| w as f64).sum();
        Self {
            peaks: [0.08; NUM_BANDS],
            hann,
            window_scale: 2.0 / sum_w,
            fft,
            buf: vec![Complex::new(0.0, 0.0); CHUNK_FRAMES],
            scratch,
        }
    }

    #[allow(dead_code)]
    pub fn reset(&mut self) {
        self.peaks = [0.08; NUM_BANDS];
    }

    pub fn analyze_and_scale(
        &mut self,
        raw_bytes: &[u8],
        volume: i32,
    ) -> (Vec<u8>, [f64; NUM_BANDS], f64, f64, f64, f64) {
        let vol_clamped = volume.clamp(0, 100);
        let gain = (vol_clamped as f64 / 100.0).powf(1.6) as f32;
        let viz_scale = if vol_clamped <= 0 {
            0.0
        } else {
            0.45 + 0.55 * (vol_clamped as f64 / 100.0)
        };

        let n_i16 = raw_bytes.len() / 2;
        let n_frames = n_i16 / CHANNELS;
        if n_frames == 0 {
            return (raw_bytes.to_vec(), [0.0; NUM_BANDS], 0.0, 0.0, 0.0, 0.0);
        }

        let mut sq_sum = 0.0_f64;
        for f in 0..CHUNK_FRAMES {
            if f < n_frames {
                let off = f * 4;
                let l = i16::from_le_bytes([raw_bytes[off], raw_bytes[off + 1]]) as f32;
                let r = i16::from_le_bytes([raw_bytes[off + 2], raw_bytes[off + 3]]) as f32;
                let mono = (l + r) * (0.5 / 32768.0);
                sq_sum += (mono as f64) * (mono as f64);
                self.buf[f] = Complex::new(mono * self.hann[f], 0.0);
            } else {
                self.buf[f] = Complex::new(0.0, 0.0);
            }
        }

        let rms = (sq_sum / n_frames as f64).sqrt();
        let mut bands = [0.0_f64; NUM_BANDS];
        let (bass, mid, treble, energy) = if rms < 1e-4 || vol_clamped <= 0 {
            for p in &mut self.peaks {
                *p = (*p * 0.992).max(0.08);
            }
            (0.0, 0.0, 0.0, 0.0)
        } else {
            self.fft.process_with_scratch(&mut self.buf, &mut self.scratch);
            for (i, &(lo, hi)) in BAND_BINS.iter().enumerate() {
                let raw_val = if hi > lo {
                    let mut acc = 0.0_f64;
                    for k in lo..hi {
                        let c = self.buf[k];
                        acc += ((c.re as f64).hypot(c.im as f64)) * self.window_scale;
                    }
                    acc / (hi - lo) as f64
                } else {
                    let c = self.buf[lo];
                    ((c.re as f64).hypot(c.im as f64)) * self.window_scale
                };
                let tilt = 1.0 + (i as f64 / (NUM_BANDS - 1) as f64) * 1.45;
                let tilted = raw_val * tilt;
                let peak = (self.peaks[i] * 0.992).max(tilted).max(0.08);
                self.peaks[i] = peak;
                let norm = (tilted / peak).clamp(0.0, 1.0);
                bands[i] = round3(norm.powf(0.78) * viz_scale);
            }
            let bass = round3((bands[0] + bands[1] + bands[2]) / 3.0);
            let mid = round3((bands[3] + bands[4] + bands[5] + bands[6] + bands[7]) / 5.0);
            let treble = round3((bands[8] + bands[9] + bands[10] + bands[11]) / 4.0);
            let rms_norm = (rms * 3.8).min(1.0) * viz_scale;
            let energy = round3((0.45 * bass + 0.25 * mid + 0.1 * treble + 0.2 * rms_norm).min(1.0));
            (bass, mid, treble, energy)
        };

        let scaled_bytes = if (gain - 1.0).abs() < 1e-3 {
            raw_bytes.to_vec()
        } else if gain <= 0.0 {
            vec![0u8; raw_bytes.len()]
        } else {
            let mut out = vec![0u8; raw_bytes.len()];
            for i in 0..n_i16 {
                let off = i * 2;
                let s = i16::from_le_bytes([raw_bytes[off], raw_bytes[off + 1]]) as f32;
                let scaled = (s * gain).clamp(-32768.0, 32767.0) as i16;
                let le = scaled.to_le_bytes();
                out[off] = le[0];
                out[off + 1] = le[1];
            }
            out
        };

        (scaled_bytes, bands, bass, mid, treble, energy)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_fft_sine_wave_and_silence() {
        let mut an = BandAnalyzer::new();
        let silence = vec![0u8; CHUNK_BYTES];
        let (_, bands, bass, mid, treble, energy) = an.analyze_and_scale(&silence, 80);
        assert_eq!(bands, [0.0; NUM_BANDS]);
        assert_eq!(energy, 0.0);
        assert_eq!(bass + mid + treble, 0.0);

        // 440 Hz stereo sine wave -> energy should show up in mid bands
        let mut sine = vec![0u8; CHUNK_BYTES];
        for f in 0..CHUNK_FRAMES {
            let t = f as f32 / SAMPLE_RATE as f32;
            let v = ((2.0 * PI * 440.0 * t).sin() * 20000.0) as i16;
            let b = v.to_le_bytes();
            let off = f * 4;
            sine[off] = b[0];
            sine[off + 1] = b[1];
            sine[off + 2] = b[0];
            sine[off + 3] = b[1];
        }
        let (scaled, bands, _bass, mid, _treble, energy) = an.analyze_and_scale(&sine, 80);
        assert_eq!(scaled.len(), CHUNK_BYTES);
        assert!(mid > 0.1, "expected mid energy for 440Hz tone, got {:?}", bands);
        assert!(energy > 0.1);
    }
}
