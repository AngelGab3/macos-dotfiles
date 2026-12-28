use sequoia_core::macos::enriched_path;
use serde::Serialize;
use std::f32::consts::PI;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

pub const TARGET_SAMPLE_RATE: u32 = 48000;
pub const WAVEFORM_BINS: usize = 600;

#[derive(Debug, Clone, Copy, Serialize)]
pub struct WaveBin {
    pub peak: f32,
    pub low: f32,
    pub mid: f32,
    pub high: f32,
}

#[derive(Debug, Clone)]
pub struct TrackBuffer {
    pub id: String,
    pub title: String,
    pub artist: String,
    pub source: String,
    #[allow(dead_code)]
    pub path: PathBuf,
    pub sample_rate: u32,
    /// Interleaved stereo L/R PCM samples at `sample_rate`.
    pub samples: Vec<i16>,
    pub total_frames: usize,
    pub duration_sec: f64,
    pub bpm: f64,
    pub first_beat_sec: f64,
    pub waveform: Vec<WaveBin>,
}

pub fn decode_and_analyze(
    path: &Path,
    title: &str,
    artist: &str,
    id: &str,
    source: &str,
) -> Result<TrackBuffer, String> {
    if !path.is_file() {
        return Err(format!("Archivo no encontrado: {}", path.display()));
    }

    let mut child = Command::new("ffmpeg")
        .env("PATH", enriched_path())
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-i",
        ])
        .arg(path)
        .args([
            "-vn",
            "-f",
            "s16le",
            "-ac",
            "2",
            "-ar",
            "48000",
            "pipe:1",
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("No se pudo lanzar ffmpeg: {}", e))?;

    let mut raw_bytes = Vec::with_capacity(4 * 1024 * 1024);
    if let Some(mut stdout) = child.stdout.take() {
        stdout
            .read_to_end(&mut raw_bytes)
            .map_err(|e| format!("Error leyendo PCM de ffmpeg: {}", e))?;
    }
    let mut err_buf = Vec::new();
    if let Some(mut stderr) = child.stderr.take() {
        let _ = stderr.read_to_end(&mut err_buf);
    }
    let status = child
        .wait()
        .map_err(|e| format!("Error esperando ffmpeg: {}", e))?;
    if !status.success() || raw_bytes.len() < 4 {
        let err_msg = String::from_utf8_lossy(&err_buf);
        let trimmed = err_msg.trim();
        return Err(if trimmed.is_empty() {
            "ffmpeg no produjo audio válido".to_string()
        } else {
            format!("ffmpeg falló: {}", trimmed.lines().next().unwrap_or(trimmed))
        });
    }

    // Align to stereo frame (4 bytes = 2 * i16)
    let frame_bytes = (raw_bytes.len() / 4) * 4;
    let total_frames = frame_bytes / 4;
    let mut samples = Vec::with_capacity(total_frames * 2);
    for chunk in raw_bytes[..frame_bytes].chunks_exact(2) {
        samples.push(i16::from_le_bytes([chunk[0], chunk[1]]));
    }

    let duration_sec = total_frames as f64 / TARGET_SAMPLE_RATE as f64;
    let waveform = compute_waveform(&samples, WAVEFORM_BINS);
    let (bpm, first_beat_sec) = detect_bpm(&samples, TARGET_SAMPLE_RATE);

    Ok(TrackBuffer {
        id: id.to_string(),
        title: title.to_string(),
        artist: artist.to_string(),
        source: source.to_string(),
        path: path.to_path_buf(),
        sample_rate: TARGET_SAMPLE_RATE,
        samples,
        total_frames,
        duration_sec,
        bpm,
        first_beat_sec,
        waveform,
    })
}

pub fn compute_waveform(samples: &[i16], num_bins: usize) -> Vec<WaveBin> {
    let total_frames = samples.len() / 2;
    if total_frames == 0 || num_bins == 0 {
        return vec![
            WaveBin {
                peak: 0.0,
                low: 0.0,
                mid: 0.0,
                high: 0.0,
            };
            num_bins
        ];
    }

    // Simple 1-pole crossover estimates (~250 Hz and ~2.5 kHz at 48 kHz)
    let a_low = 1.0 - (-2.0 * PI * 250.0 / 48000.0).exp();
    let a_mid = 1.0 - (-2.0 * PI * 2500.0 / 48000.0).exp();
    let mut lp_low = 0.0_f32;
    let mut lp_mid = 0.0_f32;

    let mut bins = vec![
        WaveBin {
            peak: 0.0,
            low: 0.0,
            mid: 0.0,
            high: 0.0,
        };
        num_bins
    ];

    let frames_per_bin = total_frames as f64 / num_bins as f64;
    let mut counts = vec![0u32; num_bins];

    for f in 0..total_frames {
        let off = f * 2;
        let l = samples[off] as f32 / 32768.0;
        let r = samples[off + 1] as f32 / 32768.0;
        let mono = 0.5 * (l + r);

        lp_low += a_low * (mono - lp_low);
        lp_mid += a_mid * (mono - lp_mid);
        let low_sig = lp_low;
        let mid_sig = lp_mid - lp_low;
        let high_sig = mono - lp_mid;

        let idx = ((f as f64 / frames_per_bin) as usize).min(num_bins - 1);
        let b = &mut bins[idx];
        let a_pk = mono.abs();
        if a_pk > b.peak {
            b.peak = a_pk;
        }
        b.low += low_sig * low_sig;
        b.mid += mid_sig * mid_sig;
        b.high += high_sig * high_sig;
        counts[idx] += 1;
    }

    let mut max_band = 1e-5_f32;
    for (b, &cnt) in bins.iter_mut().zip(counts.iter()) {
        if cnt > 0 {
            let inv = 1.0 / cnt as f32;
            b.low = (b.low * inv).sqrt();
            b.mid = (b.mid * inv).sqrt();
            b.high = (b.high * inv).sqrt();
            let tot = (b.low + b.mid + b.high).max(1e-5);
            if tot > max_band {
                max_band = tot;
            }
        }
    }

    for b in &mut bins {
        b.low = (b.low / max_band * 1.6).clamp(0.0, 1.0);
        b.mid = (b.mid / max_band * 1.8).clamp(0.0, 1.0);
        b.high = (b.high / max_band * 2.4).clamp(0.0, 1.0);
        b.peak = b.peak.clamp(0.0, 1.0);
    }

    bins
}

/// Kick-band onset flux + autocorrelation BPM detector (70–175 BPM) with phase alignment.
pub fn detect_bpm(samples: &[i16], sample_rate: u32) -> (f64, f64) {
    let total_frames = samples.len() / 2;
    let sr = sample_rate as f64;
    let hop: usize = 512;
    let num_hops = total_frames / hop;
    if num_hops < 120 || sr <= 0.0 {
        return (120.0, 0.0);
    }

    // Use up to 60 seconds starting at ~15% into the track to avoid silent intros
    let env_sr = sr / hop as f64;
    let max_analysis_hops = (60.0 * env_sr) as usize;
    let start_hop = if num_hops > max_analysis_hops + 40 {
        ((num_hops - max_analysis_hops) / 4).min(num_hops / 6)
    } else {
        0
    };
    let use_hops = (num_hops - start_hop).min(max_analysis_hops);

    // 1-pole low-pass (~180 Hz) to isolate kick/bass energy
    let alpha = 1.0 - (-2.0 * PI * 180.0 / sample_rate as f32).exp();
    let mut lp = 0.0_f32;
    let mut energy = Vec::with_capacity(use_hops);
    for h in 0..use_hops {
        let base_frame = (start_hop + h) * hop;
        let mut sum_sq = 0.0_f64;
        for j in 0..hop {
            let off = (base_frame + j) * 2;
            let mono = (samples[off] as f32 + samples[off + 1] as f32) * (0.5 / 32768.0);
            lp += alpha * (mono - lp);
            sum_sq += (lp as f64) * (lp as f64);
        }
        energy.push((sum_sq / hop as f64).sqrt());
    }

    // Half-wave rectified onset flux
    let mut flux = vec![0.0_f64; use_hops];
    for i in 1..use_hops {
        let diff = energy[i] - energy[i - 1];
        if diff > 0.0 {
            flux[i] = diff;
        }
    }

    // Subtract local mean so sustained pads don't dominate
    let mut onset = vec![0.0_f64; use_hops];
    let win = 8usize;
    for i in 0..use_hops {
        let lo = i.saturating_sub(win);
        let hi = (i + win + 1).min(use_hops);
        let avg: f64 = flux[lo..hi].iter().sum::<f64>() / (hi - lo) as f64;
        let v = flux[i] - avg * 0.8;
        onset[i] = if v > 0.0 { v } else { 0.0 };
    }

    let flux_energy: f64 = onset.iter().map(|v| v * v).sum();
    if flux_energy < 1e-8 {
        return (120.0, 0.0);
    }

    // Autocorrelation over BPM range 70..=175 with Gaussian perceptual prior around 120 BPM
    let min_lag = ((60.0 / 175.0) * env_sr).floor().max(1.0) as usize;
    let max_lag = ((60.0 / 70.0) * env_sr).ceil() as usize;
    if max_lag + 2 >= use_hops {
        return (120.0, 0.0);
    }

    let mut best_bpm = 120.0_f64;
    let mut best_score = -1.0_f64;
    let mut scores = vec![0.0_f64; max_lag + 2];

    for lag in min_lag..=max_lag {
        let count = use_hops - lag;
        let mut ac = 0.0_f64;
        for i in 0..count {
            ac += onset[i] * onset[i + lag];
        }
        // Reinforce double-period beat alignment (2 * lag)
        let mut ac2 = 0.0_f64;
        if lag * 2 < use_hops {
            let count2 = use_hops - lag * 2;
            for i in 0..count2 {
                ac2 += onset[i] * onset[i + lag * 2];
            }
            ac2 /= count2 as f64;
        }
        let raw = ac / count as f64 + 0.35 * ac2;
        scores[lag] = raw;

        let bpm = 60.0 * env_sr / lag as f64;
        let log_dist = (bpm / 120.0).ln();
        let prior = (-(log_dist * log_dist) / (2.0 * 0.45 * 0.45)).exp();
        let score = raw * prior;
        if score > best_score {
            best_score = score;
            best_bpm = bpm;
        }
    }

    // Parabolic refinement around winning lag
    let best_lag = (60.0 * env_sr / best_bpm).round() as usize;
    if best_lag > min_lag && best_lag < max_lag {
        let y0 = scores[best_lag - 1];
        let y1 = scores[best_lag];
        let y2 = scores[best_lag + 1];
        let denom = y0 - 2.0 * y1 + y2;
        if denom.abs() > 1e-12 {
            let delta = (0.5 * (y0 - y2) / denom).clamp(-0.5, 0.5);
            let refined_lag = best_lag as f64 + delta;
            if refined_lag > 0.0 {
                best_bpm = 60.0 * env_sr / refined_lag;
            }
        }
    }

    let bpm_rounded = (best_bpm.clamp(70.0, 175.0) * 10.0).round() / 10.0;

    // Phase-grid alignment to locate first beat offset inside one beat period
    let period_hops = (60.0 * env_sr / bpm_rounded).max(1.0);
    let steps = (period_hops.ceil() as usize).max(1);
    let mut best_phase = 0usize;
    let mut best_phase_sum = -1.0_f64;
    for p in 0..steps {
        let mut s = 0.0_f64;
        let mut k = 0usize;
        loop {
            let pos = (p as f64 + k as f64 * period_hops).round() as usize;
            if pos >= use_hops {
                break;
            }
            s += onset[pos];
            k += 1;
        }
        if s > best_phase_sum {
            best_phase_sum = s;
            best_phase = p;
        }
    }

    let beat_sec = 60.0 / bpm_rounded;
    let abs_beat_sec = (start_hop as f64 + best_phase as f64) * (hop as f64 / sr);
    let first_beat_sec = abs_beat_sec.rem_euclid(beat_sec);

    (bpm_rounded, first_beat_sec)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_synthetic_120_bpm_detection_and_waveform() {
        let sr = 48000usize;
        let duration = 10usize;
        let total_frames = sr * duration;
        let mut samples = vec![0i16; total_frames * 2];

        // 120 BPM = beat every 0.5 seconds (24000 frames)
        let beat_frames = sr / 2;
        for b in 0..(duration * 2) {
            let start = b * beat_frames;
            for j in 0..2400 {
                if start + j >= total_frames {
                    break;
                }
                let t = j as f32 / sr as f32;
                let env = (-t * 28.0).exp();
                // Pitch-dropping kick from 120 Hz -> 50 Hz
                let phase = 2.0 * PI * (55.0 * t + 1.2 * (1.0 - (-t * 30.0).exp()));
                let val = (phase.sin() * env * 28000.0).clamp(-32768.0, 32767.0) as i16;
                let off = (start + j) * 2;
                samples[off] = val;
                samples[off + 1] = val;
            }
        }

        let (bpm, _first_beat) = detect_bpm(&samples, sr as u32);
        assert!(
            (bpm - 120.0).abs() <= 2.0,
            "expected ~120 BPM, got {:.2}",
            bpm
        );

        let wf = compute_waveform(&samples, WAVEFORM_BINS);
        assert_eq!(wf.len(), WAVEFORM_BINS);
        let non_empty = wf.iter().filter(|b| b.peak > 0.05).count();
        assert!(non_empty > 20, "expected non-empty waveform bins, got {}", non_empty);
    }
}
