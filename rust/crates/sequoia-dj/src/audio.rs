use crate::deck::DeckState;
use crate::dsp::{crossfader_gains, soft_limit, MasterFftAnalyzer, FFT_CHUNK_FRAMES, NUM_BANDS};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{Device, SampleFormat, SizedSample, Stream, StreamConfig};
use serde_json::json;
use std::net::UdpSocket;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

const FFT_RING_CAP: usize = 8192;
const CUE_RING_CAP: usize = 8192;
const DJ_UDP_ADDR: &str = "127.0.0.1:8768";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CueOutputMode {
    Off,
    SplitMono,
    DualDevice,
}

impl CueOutputMode {
    pub fn label(self) -> &'static str {
        match self {
            CueOutputMode::Off => "Off",
            CueOutputMode::SplitMono => "Split L/R",
            CueOutputMode::DualDevice => "Dual Device",
        }
    }

    pub fn next(self) -> Self {
        match self {
            CueOutputMode::Off => CueOutputMode::SplitMono,
            CueOutputMode::SplitMono => CueOutputMode::DualDevice,
            CueOutputMode::DualDevice => CueOutputMode::Off,
        }
    }
}

pub struct RingBuffer<T: Copy> {
    buf: Vec<T>,
    cap: usize,
    read_idx: usize,
    write_idx: usize,
    len: usize,
}

impl<T: Copy + Default> RingBuffer<T> {
    pub fn new(capacity: usize) -> Self {
        Self {
            buf: vec![T::default(); capacity],
            cap: capacity,
            read_idx: 0,
            write_idx: 0,
            len: 0,
        }
    }

    #[inline]
    pub fn push(&mut self, item: T) {
        self.buf[self.write_idx] = item;
        self.write_idx = (self.write_idx + 1) % self.cap;
        if self.len < self.cap {
            self.len += 1;
        } else {
            self.read_idx = (self.read_idx + 1) % self.cap;
        }
    }

    #[inline]
    pub fn pop(&mut self) -> Option<T> {
        if self.len == 0 {
            return None;
        }
        let item = self.buf[self.read_idx];
        self.read_idx = (self.read_idx + 1) % self.cap;
        self.len -= 1;
        Some(item)
    }

    pub fn drain_into(&mut self, out: &mut Vec<T>) {
        while let Some(item) = self.pop() {
            out.push(item);
        }
    }

    pub fn clear(&mut self) {
        self.read_idx = 0;
        self.write_idx = 0;
        self.len = 0;
    }
}

pub struct MixerEngine {
    pub decks: [DeckState; 2],
    pub crossfader: f32,
    pub master_vol: f32,
    pub cue_vol: f32,
    /// 0.0 = pure PFL Cue, 1.0 = pure Master in headphones
    pub cue_mix: f32,
    pub cue_mode: CueOutputMode,
    pub master_vu_l: f32,
    pub master_vu_r: f32,
    pub master_bands: [f32; NUM_BANDS],
    pub fft_ring: RingBuffer<f32>,
    pub cue_ring: RingBuffer<(f32, f32)>,
}

impl MixerEngine {
    pub fn new(sample_rate: f32) -> Self {
        Self {
            decks: [DeckState::new(sample_rate), DeckState::new(sample_rate)],
            crossfader: 0.0,
            master_vol: 0.85,
            cue_vol: 0.85,
            cue_mix: 0.0,
            cue_mode: CueOutputMode::Off,
            master_vu_l: 0.0,
            master_vu_r: 0.0,
            master_bands: [0.0; NUM_BANDS],
            fft_ring: RingBuffer::new(FFT_RING_CAP),
            cue_ring: RingBuffer::new(CUE_RING_CAP),
        }
    }

    pub fn active_title_and_bpm(&self) -> (String, f64, bool) {
        let a = &self.decks[0];
        let b = &self.decks[1];
        let any_playing = a.playing || b.playing;
        let primary = if a.playing && !b.playing {
            a
        } else if b.playing && !a.playing {
            b
        } else if self.crossfader > 0.2 {
            b
        } else {
            a
        };
        let title = primary
            .track
            .as_ref()
            .map(|t| t.title.clone())
            .unwrap_or_else(|| "Sequoia DJ Mix".to_string());
        let bpm = primary.effective_bpm();
        (title, (bpm * 10.0).round() / 10.0, any_playing)
    }

    #[inline]
    pub fn render_stereo_frame(&mut self, output_sr: f32) -> (f32, f32) {
        let (a_l, a_r) = self.decks[0].render_frame(output_sr);
        let (b_l, b_r) = self.decks[1].render_frame(output_sr);
        let (ga, gb) = crossfader_gains(self.crossfader);

        let master_l = soft_limit((a_l * ga + b_l * gb) * self.master_vol);
        let master_r = soft_limit((a_r * ga + b_r * gb) * self.master_vol);

        self.master_vu_l = (self.master_vu_l * 0.9992).max(master_l.abs().min(1.2));
        self.master_vu_r = (self.master_vu_r * 0.9992).max(master_r.abs().min(1.2));

        // Feed mono master downmix into FFT ring for desktop widget visualizer
        self.fft_ring.push(0.5 * (master_l + master_r));

        // Headphone Cue bus
        let mut cue_l = 0.0_f32;
        let mut cue_r = 0.0_f32;
        if self.decks[0].cue_enabled {
            cue_l += a_l;
            cue_r += a_r;
        }
        if self.decks[1].cue_enabled {
            cue_l += b_l;
            cue_r += b_r;
        }
        let mix = self.cue_mix.clamp(0.0, 1.0);
        let hp_l = soft_limit((cue_l * (1.0 - mix) + master_l * mix) * self.cue_vol);
        let hp_r = soft_limit((cue_r * (1.0 - mix) + master_r * mix) * self.cue_vol);

        match self.cue_mode {
            CueOutputMode::Off => (master_l, master_r),
            CueOutputMode::SplitMono => {
                let m_mono = 0.5 * (master_l + master_r);
                let c_mono = 0.5 * (hp_l + hp_r);
                (m_mono, c_mono)
            }
            CueOutputMode::DualDevice => {
                self.cue_ring.push((hp_l, hp_r));
                (master_l, master_r)
            }
        }
    }
}

pub fn list_output_devices() -> Vec<String> {
    let host = cpal::default_host();
    let Ok(devices) = host.output_devices() else {
        return Vec::new();
    };
    let mut names = Vec::new();
    for dev in devices {
        if let Ok(name) = dev.name() {
            let trimmed = name.trim().to_string();
            if !trimmed.is_empty() && !names.contains(&trimmed) {
                names.push(trimmed);
            }
        }
    }
    names
}

fn find_output_device(name: Option<&str>) -> Result<Device, String> {
    let host = cpal::default_host();
    if let Some(target) = name.filter(|s| !s.is_empty()) {
        if let Ok(mut devs) = host.output_devices() {
            if let Some(dev) = devs.find(|d| d.name().ok().as_deref() == Some(target)) {
                return Ok(dev);
            }
        }
    }
    host.default_output_device()
        .ok_or_else(|| "No hay dispositivo de salida de audio disponible".to_string())
}

fn build_master_stream(
    device: &Device,
    engine: Arc<Mutex<MixerEngine>>,
) -> Result<(Stream, u32), String> {
    let supported = device
        .default_output_config()
        .map_err(|e| format!("Configuración de audio falló: {}", e))?;
    let sample_format = supported.sample_format();
    let config: StreamConfig = supported.into();
    let sr = config.sample_rate.0;
    let channels = config.channels as usize;

    let stream = match sample_format {
        SampleFormat::F32 => build_master_typed::<f32>(device, &config, channels, sr as f32, engine)?,
        SampleFormat::I16 => build_master_typed::<i16>(device, &config, channels, sr as f32, engine)?,
        SampleFormat::U16 => build_master_typed::<u16>(device, &config, channels, sr as f32, engine)?,
        other => return Err(format!("Formato de muestra no soportado: {:?}", other)),
    };
    stream
        .play()
        .map_err(|e| format!("Error iniciando stream de audio: {}", e))?;
    Ok((stream, sr))
}

fn build_master_typed<T>(
    device: &Device,
    config: &StreamConfig,
    channels: usize,
    sr: f32,
    engine: Arc<Mutex<MixerEngine>>,
) -> Result<Stream, String>
where
    T: SizedSample + cpal::FromSample<f32>,
{
    device
        .build_output_stream(
            config,
            move |data: &mut [T], _| {
                if let Ok(mut eng) = engine.try_lock() {
                    if channels == 0 {
                        return;
                    }
                    for frame in data.chunks_mut(channels) {
                        let (l, r) = eng.render_stereo_frame(sr);
                        if channels == 1 {
                            frame[0] = T::from_sample(0.5 * (l + r));
                        } else {
                            frame[0] = T::from_sample(l);
                            frame[1] = T::from_sample(r);
                            for ch in frame.iter_mut().skip(2) {
                                *ch = T::from_sample(0.0);
                            }
                        }
                    }
                } else {
                    for sample in data.iter_mut() {
                        *sample = T::from_sample(0.0);
                    }
                }
            },
            |_| {},
            None,
        )
        .map_err(|e| format!("No se pudo crear stream master: {}", e))
}

fn build_cue_stream(
    device: &Device,
    engine: Arc<Mutex<MixerEngine>>,
) -> Result<Stream, String> {
    let supported = device
        .default_output_config()
        .map_err(|e| format!("Configuración de audífonos falló: {}", e))?;
    let sample_format = supported.sample_format();
    let config: StreamConfig = supported.into();
    let channels = config.channels as usize;

    let stream = match sample_format {
        SampleFormat::F32 => build_cue_typed::<f32>(device, &config, channels, engine)?,
        SampleFormat::I16 => build_cue_typed::<i16>(device, &config, channels, engine)?,
        SampleFormat::U16 => build_cue_typed::<u16>(device, &config, channels, engine)?,
        other => return Err(format!("Formato cue no soportado: {:?}", other)),
    };
    stream
        .play()
        .map_err(|e| format!("Error iniciando stream cue: {}", e))?;
    Ok(stream)
}

fn build_cue_typed<T>(
    device: &Device,
    config: &StreamConfig,
    channels: usize,
    engine: Arc<Mutex<MixerEngine>>,
) -> Result<Stream, String>
where
    T: SizedSample + cpal::FromSample<f32>,
{
    device
        .build_output_stream(
            config,
            move |data: &mut [T], _| {
                if let Ok(mut eng) = engine.try_lock() {
                    if channels == 0 {
                        return;
                    }
                    for frame in data.chunks_mut(channels) {
                        let (l, r) = eng.cue_ring.pop().unwrap_or((0.0, 0.0));
                        if channels == 1 {
                            frame[0] = T::from_sample(0.5 * (l + r));
                        } else {
                            frame[0] = T::from_sample(l);
                            frame[1] = T::from_sample(r);
                            for ch in frame.iter_mut().skip(2) {
                                *ch = T::from_sample(0.0);
                            }
                        }
                    }
                } else {
                    for sample in data.iter_mut() {
                        *sample = T::from_sample(0.0);
                    }
                }
            },
            |_| {},
            None,
        )
        .map_err(|e| format!("No se pudo crear stream cue: {}", e))
}

pub struct AudioSystem {
    pub engine: Arc<Mutex<MixerEngine>>,
    master_stream: Option<Stream>,
    cue_stream: Option<Stream>,
    pub active_master_name: String,
    pub active_cue_name: String,
    pub sample_rate: u32,
    stop_fft: Arc<AtomicBool>,
    fft_thread: Option<JoinHandle<()>>,
    pub udp_active: Arc<AtomicBool>,
}

impl AudioSystem {
    pub fn new() -> Result<Self, String> {
        let engine = Arc::new(Mutex::new(MixerEngine::new(48000.0)));
        let stop_fft = Arc::new(AtomicBool::new(false));
        let udp_active = Arc::new(AtomicBool::new(false));

        let mut sys = Self {
            engine,
            master_stream: None,
            cue_stream: None,
            active_master_name: "Default".to_string(),
            active_cue_name: String::new(),
            sample_rate: 48000,
            stop_fft,
            fft_thread: None,
            udp_active,
        };

        sys.restart_streams(None, CueOutputMode::Off, None)?;
        sys.start_fft_thread();
        Ok(sys)
    }

    pub fn restart_streams(
        &mut self,
        master_device: Option<&str>,
        cue_mode: CueOutputMode,
        cue_device: Option<&str>,
    ) -> Result<(), String> {
        self.master_stream.take();
        self.cue_stream.take();

        {
            let mut eng = self.engine.lock().unwrap();
            eng.cue_mode = cue_mode;
            eng.cue_ring.clear();
        }

        let master_dev = find_output_device(master_device)?;
        let master_name = master_dev.name().unwrap_or_else(|_| "Default".to_string());
        let (master_stream, sr) = build_master_stream(&master_dev, Arc::clone(&self.engine))?;
        self.master_stream = Some(master_stream);
        self.active_master_name = master_name;
        self.sample_rate = sr;

        if cue_mode == CueOutputMode::DualDevice {
            let cue_dev = find_output_device(cue_device)?;
            let cname = cue_dev.name().unwrap_or_else(|_| "Default".to_string());
            match build_cue_stream(&cue_dev, Arc::clone(&self.engine)) {
                Ok(cs) => {
                    self.cue_stream = Some(cs);
                    self.active_cue_name = cname;
                }
                Err(e) => {
                    let mut eng = self.engine.lock().unwrap();
                    eng.cue_mode = CueOutputMode::Off;
                    self.active_cue_name.clear();
                    return Err(e);
                }
            }
        } else {
            self.active_cue_name.clear();
        }

        Ok(())
    }

    fn start_fft_thread(&mut self) {
        let engine = Arc::clone(&self.engine);
        let stop = Arc::clone(&self.stop_fft);
        let udp_active = Arc::clone(&self.udp_active);

        let handle = thread::spawn(move || {
            let mut analyzer = MasterFftAnalyzer::new();
            let mut pending: Vec<f32> = Vec::with_capacity(FFT_RING_CAP);
            let sock = UdpSocket::bind("127.0.0.1:0").ok();
            let mut was_sending = false;

            while !stop.load(Ordering::Relaxed) {
                thread::sleep(Duration::from_millis(33)); // ~30 Hz

                let (title, bpm, any_playing) = {
                    let mut eng = engine.lock().unwrap();
                    eng.fft_ring.drain_into(&mut pending);
                    let info = eng.active_title_and_bpm();
                    if !info.2 {
                        for b in &mut eng.master_bands {
                            *b *= 0.72;
                            if *b < 0.005 {
                                *b = 0.0;
                            }
                        }
                    }
                    info
                };

                if pending.len() > FFT_CHUNK_FRAMES * 3 {
                    let drop_n = pending.len() - FFT_CHUNK_FRAMES * 2;
                    pending.drain(..drop_n);
                }

                if pending.len() >= FFT_CHUNK_FRAMES {
                    let start = pending.len() - FFT_CHUNK_FRAMES;
                    let slice = &pending[start..];
                    let (bands, bass, mid, treble, energy) = analyzer.analyze_mono(slice);
                    pending.clear();

                    {
                        let mut eng = engine.lock().unwrap();
                        for i in 0..NUM_BANDS {
                            eng.master_bands[i] = bands[i] as f32;
                        }
                    }

                    if any_playing {
                        if let Some(ref s) = sock {
                            let pkt = json!({
                                "type": "viz",
                                "b": bands,
                                "ba": bass,
                                "mi": mid,
                                "tr": treble,
                                "e": energy,
                                "title": title,
                                "bpm": bpm,
                            });
                            if let Ok(bytes) = serde_json::to_vec(&pkt) {
                                let _ = s.send_to(&bytes, DJ_UDP_ADDR);
                                was_sending = true;
                                udp_active.store(true, Ordering::Relaxed);
                            }
                        }
                    }
                } else if !any_playing && was_sending {
                    if let Some(ref s) = sock {
                        let _ = s.send_to(br#"{"type":"stop"}"#, DJ_UDP_ADDR);
                    }
                    was_sending = false;
                    udp_active.store(false, Ordering::Relaxed);
                }
            }

            if let Some(ref s) = sock {
                let _ = s.send_to(br#"{"type":"stop"}"#, DJ_UDP_ADDR);
            }
            udp_active.store(false, Ordering::Relaxed);
        });

        self.fft_thread = Some(handle);
    }
}

impl Drop for AudioSystem {
    fn drop(&mut self) {
        self.stop_fft.store(true, Ordering::SeqCst);
        self.master_stream.take();
        self.cue_stream.take();
        if let Some(h) = self.fft_thread.take() {
            let _ = h.join();
        }
    }
}

pub fn pause_yt_daemon_if_playing() {
    thread::spawn(|| {
        let agent = ureq::AgentBuilder::new()
            .timeout_connect(Duration::from_millis(600))
            .timeout_read(Duration::from_millis(800))
            .build();
        if let Ok(resp) = agent.get("http://127.0.0.1:8767/api/state").call() {
            if let Ok(val) = resp.into_json::<serde_json::Value>() {
                let is_playing = val.get("status").and_then(|v| v.as_str()) == Some("playing");
                let is_dj = val
                    .get("track")
                    .and_then(|t| t.get("source"))
                    .and_then(|s| s.as_str())
                    == Some("dj");
                if is_playing && !is_dj {
                    let _ = agent
                        .post("http://127.0.0.1:8767/api/stop")
                        .send_json(json!({}));
                }
            }
        }
    });
}
