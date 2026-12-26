use regex::Regex;
use sequoia_core::cache::cached_call;
use sequoia_core::config::{cache_dir, config_dir, ensure_dirs};
#[cfg(target_os = "macos")]
use sequoia_core::macos::cfstring_to_string_and_release;
use sequoia_core::macos::{is_pid_alive, resolve_bin, run_command_timeout};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::thread;
use std::time::Duration;

pub const VIRTUAL_OUTPUT_NEEDLES: &[&str] = &[
    "Microsoft Teams Audio",
    "ZoomAudioDevice",
    "ParrotAudioPlugin",
    "BlackHole 2ch",
];

pub const AUDIO_MINOR_TYPES: &[&str] = &[
    "headset",
    "headphones",
    "speaker",
    "audio",
    "portable audio",
    "car audio",
    "hifi",
];

pub fn eq_config_file() -> PathBuf {
    config_dir().join("audio_eq.json")
}

pub fn eq_pid_file() -> PathBuf {
    cache_dir().join("audio_eq.pid")
}

pub fn eq_status_file() -> PathBuf {
    cache_dir().join("audio_eq_status.json")
}

pub fn find_pid_file() -> PathBuf {
    PathBuf::from("/tmp/yt-find-buds.pid")
}

pub fn preset_bands(name: &str) -> Option<[f64; 8]> {
    match name {
        "Standard" => Some([0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0]),
        "Bass Boost" => Some([5.5, 4.5, 2.5, 0.0, -0.5, 0.5, 1.5, 1.0]),
        "Clear Voice" => Some([-2.0, -1.0, 0.5, 3.0, 4.5, 3.5, 1.5, 0.0]),
        "Immersive" => Some([3.5, 2.0, 0.5, -1.5, 0.5, 2.5, 4.0, 3.5]),
        "Custom 1" => Some([3.0, 2.0, 2.0, -2.5, -1.0, 0.5, 4.5, 3.0]),
        "Custom 2" => Some([1.5, 1.0, 0.0, 1.0, 2.0, 1.5, 2.5, 2.0]),
        _ => None,
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EqConfig {
    pub enabled: bool,
    pub preset: String,
    pub bands: Vec<f64>,
    pub custom1: Vec<f64>,
    pub custom2: Vec<f64>,
    pub target_output: String,
}

impl Default for EqConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            preset: "Standard".to_string(),
            bands: preset_bands("Standard").unwrap().to_vec(),
            custom1: preset_bands("Custom 1").unwrap().to_vec(),
            custom2: preset_bands("Custom 2").unwrap().to_vec(),
            target_output: String::new(),
        }
    }
}

pub fn sanitize_bands(raw: Option<&[Value]>, fallback: &[f64]) -> Vec<f64> {
    let Some(arr) = raw else {
        return fallback.to_vec();
    };
    if arr.len() != 8 {
        return fallback.to_vec();
    }
    arr.iter()
        .enumerate()
        .map(|(i, v)| {
            let f = v
                .as_f64()
                .or_else(|| v.as_str().and_then(|s| s.trim().parse::<f64>().ok()))
                .unwrap_or_else(|| fallback.get(i).copied().unwrap_or(0.0));
            ((f.clamp(-12.0, 12.0)) * 10.0).round() / 10.0
        })
        .collect()
}

pub fn save_eq_config(cfg: &EqConfig) {
    let path = eq_config_file();
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    if let Ok(pretty) = serde_json::to_string_pretty(cfg) {
        let _ = fs::write(path, format!("{}\n", pretty));
    }
}

pub fn load_eq_config() -> EqConfig {
    let path = eq_config_file();
    if !path.exists() {
        let def = EqConfig::default();
        save_eq_config(&def);
        return def;
    }
    let Ok(raw) = fs::read_to_string(&path) else {
        return EqConfig::default();
    };
    let Ok(Value::Object(obj)) = serde_json::from_str::<Value>(&raw) else {
        return EqConfig::default();
    };
    let c1_fb = preset_bands("Custom 1").unwrap();
    let c2_fb = preset_bands("Custom 2").unwrap();
    let std_fb = preset_bands("Standard").unwrap();

    let c1 = sanitize_bands(obj.get("custom1").and_then(|v| v.as_array()).map(|v| v.as_slice()), &c1_fb);
    let c2 = sanitize_bands(obj.get("custom2").and_then(|v| v.as_array()).map(|v| v.as_slice()), &c2_fb);
    let preset = obj
        .get("preset")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("Standard")
        .to_string();
    let p_fb = preset_bands(&preset).unwrap_or(std_fb);
    let bands = sanitize_bands(obj.get("bands").and_then(|v| v.as_array()).map(|v| v.as_slice()), &p_fb);

    EqConfig {
        enabled: obj.get("enabled").and_then(|v| v.as_bool()).unwrap_or(false),
        preset,
        bands,
        custom1: c1,
        custom2: c2,
        target_output: obj
            .get("target_output")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string(),
    }
}

pub fn is_eq_running() -> bool {
    let Ok(raw) = fs::read_to_string(eq_pid_file()) else {
        return false;
    };
    let Ok(pid) = raw.trim().parse::<i32>() else {
        return false;
    };
    is_pid_alive(pid)
}

fn read_eq_status() -> (bool, String) {
    let Ok(raw) = fs::read_to_string(eq_status_file()) else {
        return (false, String::new());
    };
    let Ok(Value::Object(obj)) = serde_json::from_str::<Value>(&raw) else {
        return (false, String::new());
    };
    let mic_denied = obj
        .get("mic_denied")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let err = obj
        .get("error")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    (mic_denied, err)
}

fn get_finding_mode() -> String {
    let Ok(raw) = fs::read_to_string(find_pid_file()) else {
        return String::new();
    };
    let lines: Vec<&str> = raw.trim().lines().collect();
    if lines.len() < 2 {
        return String::new();
    }
    let Ok(pid) = lines[0].trim().parse::<i32>() else {
        return String::new();
    };
    let mode = lines[1].trim();
    if is_pid_alive(pid) && matches!(mode, "left" | "right" | "both") {
        mode.to_string()
    } else {
        String::new()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BtDevice {
    pub name: String,
    pub address: String,
    pub minor_type: String,
    pub connected: bool,
    pub battery: Option<i64>,
}

fn parse_bt_entry(entry: &Value, connected: bool) -> Option<BtDevice> {
    let obj = entry.as_object()?;
    let (name, info) = obj.iter().next()?;
    let info_obj = info.as_object()?;
    let minor = info_obj
        .get("device_minorType")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    let services = info_obj
        .get("device_services")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    let is_audio = AUDIO_MINOR_TYPES.contains(&minor.to_lowercase().as_str())
        || services.to_uppercase().contains("A2DP");
    if !is_audio {
        return None;
    }
    let addr = info_obj
        .get("device_address")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim();
    if addr.is_empty() {
        return None;
    }
    Some(BtDevice {
        name: name.trim().to_string(),
        address: addr.to_string(),
        minor_type: if minor.is_empty() {
            "Audio".to_string()
        } else {
            minor.to_string()
        },
        connected,
        battery: None,
    })
}

fn fetch_bt_devices() -> Vec<BtDevice> {
    let mut cmd = Command::new("system_profiler");
    cmd.args(["-json", "SPBluetoothDataType"]);
    let Ok(proc) = run_command_timeout(&mut cmd, Duration::from_secs(5)) else {
        return Vec::new();
    };
    if !proc.status.success() || proc.stdout.is_empty() {
        return Vec::new();
    }
    let Ok(payload) = serde_json::from_slice::<Value>(&proc.stdout) else {
        return Vec::new();
    };
    let Some(bt) = payload
        .get("SPBluetoothDataType")
        .and_then(|v| v.as_array())
        .and_then(|a| a.first())
    else {
        return Vec::new();
    };

    let mut devices = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    for (key, conn) in [
        ("device_connected", true),
        ("device_not_connected", false),
    ] {
        if let Some(arr) = bt.get(key).and_then(|v| v.as_array()) {
            for item in arr {
                if let Some(parsed) = parse_bt_entry(item, conn) {
                    if seen.insert(parsed.address.clone()) {
                        devices.push(parsed);
                    }
                }
            }
        }
    }
    devices.sort_by(|a, b| {
        let ca = if a.connected { 0 } else { 1 };
        let cb = if b.connected { 0 } else { 1 };
        ca.cmp(&cb)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    devices
}

fn parse_pmset_accps(txt: &str) -> HashMap<String, i64> {
    let mut batteries = HashMap::new();
    let re = Regex::new(r"^\s*-(.+?)\s+\(id=\d+\)\s+(\d+)%").unwrap();
    for line in txt.lines() {
        if line.contains("InternalBattery") {
            continue;
        }
        if let Some(c) = re.captures(line) {
            let name = c[1].trim().to_lowercase();
            if let Ok(pct) = c[2].parse::<i64>() {
                batteries.insert(name, pct.clamp(0, 100));
            }
        }
    }
    batteries
}

fn fetch_bt_batteries() -> HashMap<String, i64> {
    let mut cmd = Command::new("pmset");
    cmd.args(["-g", "accps"]);
    let Ok(proc) = run_command_timeout(&mut cmd, Duration::from_secs(2)) else {
        return HashMap::new();
    };
    if !proc.status.success() {
        return HashMap::new();
    }
    let txt = String::from_utf8_lossy(&proc.stdout);
    parse_pmset_accps(&txt)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CoreAudioIo {
    pub outputs: Vec<String>,
    pub current_output: String,
    pub current_input: String,
    pub mic_locked: bool,
    pub blackhole_installed: bool,
}

pub fn switch_audio_bin() -> String {
    resolve_bin("SwitchAudioSource", &["/opt/homebrew/bin/SwitchAudioSource"])
}

#[cfg(target_os = "macos")]
mod coreaudio_ffi {
    use super::cfstring_to_string_and_release;
    use std::ffi::c_void;

    const K_AUDIO_OBJECT_SYSTEM_OBJECT: u32 = 1;
    const K_AUDIO_HARDWARE_PROPERTY_DEVICES: u32 = 0x6465_7623; // 'dev#'
    const K_AUDIO_HARDWARE_PROPERTY_DEFAULT_OUTPUT_DEVICE: u32 = 0x644f_7574; // 'dOut'
    const K_AUDIO_HARDWARE_PROPERTY_DEFAULT_INPUT_DEVICE: u32 = 0x6449_6e20; // 'dIn '
    const K_AUDIO_OBJECT_PROPERTY_NAME: u32 = 0x6c6e_616d; // 'lnam'
    const K_AUDIO_DEVICE_PROPERTY_STREAM_CONFIGURATION: u32 = 0x736c_6179; // 'slay'
    const K_AUDIO_OBJECT_PROPERTY_SCOPE_GLOBAL: u32 = 0x676c_6f62; // 'glob'
    const K_AUDIO_DEVICE_PROPERTY_SCOPE_OUTPUT: u32 = 0x6f75_7470; // 'outp'
    const K_AUDIO_OBJECT_PROPERTY_ELEMENT_MAIN: u32 = 0;

    #[repr(C)]
    struct AudioObjectPropertyAddress {
        m_selector: u32,
        m_scope: u32,
        m_element: u32,
    }

    #[link(name = "CoreAudio", kind = "framework")]
    extern "C" {
        fn AudioObjectGetPropertyDataSize(
            in_object_id: u32,
            in_address: *const AudioObjectPropertyAddress,
            in_qualifier_data_size: u32,
            in_qualifier_data: *const c_void,
            out_data_size: *mut u32,
        ) -> i32;
        fn AudioObjectGetPropertyData(
            in_object_id: u32,
            in_address: *const AudioObjectPropertyAddress,
            in_qualifier_data_size: u32,
            in_qualifier_data: *const c_void,
            io_data_size: *mut u32,
            out_data: *mut c_void,
        ) -> i32;
    }

    fn device_name(dev_id: u32) -> Option<String> {
        if dev_id == 0 {
            return None;
        }
        let addr = AudioObjectPropertyAddress {
            m_selector: K_AUDIO_OBJECT_PROPERTY_NAME,
            m_scope: K_AUDIO_OBJECT_PROPERTY_SCOPE_GLOBAL,
            m_element: K_AUDIO_OBJECT_PROPERTY_ELEMENT_MAIN,
        };
        let mut cf_name: *const c_void = std::ptr::null();
        let mut size = std::mem::size_of::<*const c_void>() as u32;
        let status = unsafe {
            AudioObjectGetPropertyData(
                dev_id,
                &addr,
                0,
                std::ptr::null(),
                &mut size,
                (&mut cf_name as *mut *const c_void).cast::<c_void>(),
            )
        };
        if status != 0 || cf_name.is_null() {
            return None;
        }
        unsafe { cfstring_to_string_and_release(cf_name) }
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
    }

    fn has_output_channels(dev_id: u32) -> bool {
        let addr = AudioObjectPropertyAddress {
            m_selector: K_AUDIO_DEVICE_PROPERTY_STREAM_CONFIGURATION,
            m_scope: K_AUDIO_DEVICE_PROPERTY_SCOPE_OUTPUT,
            m_element: K_AUDIO_OBJECT_PROPERTY_ELEMENT_MAIN,
        };
        let mut size: u32 = 0;
        let status = unsafe {
            AudioObjectGetPropertyDataSize(dev_id, &addr, 0, std::ptr::null(), &mut size)
        };
        if status != 0 || size < 8 {
            return false;
        }
        // AudioBufferList: mNumberBuffers (u32 @ 0), padding (4 bytes),
        // then mBuffers[i] of 16 bytes each (mNumberChannels u32 @ +0).
        // Allocate as Vec<u64> to guarantee 8-byte alignment for AudioBuffer::mData.
        let mut aligned = vec![0u64; (size as usize).div_ceil(8)];
        let mut io_size = size;
        let status = unsafe {
            AudioObjectGetPropertyData(
                dev_id,
                &addr,
                0,
                std::ptr::null(),
                &mut io_size,
                aligned.as_mut_ptr().cast::<c_void>(),
            )
        };
        if status != 0 || (io_size as usize) < 4 {
            return false;
        }
        let written = (io_size as usize).min(aligned.len() * 8);
        let buf = unsafe {
            std::slice::from_raw_parts(aligned.as_ptr().cast::<u8>(), written)
        };
        let num_buffers = u32::from_ne_bytes([buf[0], buf[1], buf[2], buf[3]]) as usize;
        let mut channels = 0u64;
        for i in 0..num_buffers {
            let off = 8 + i * 16;
            if off + 4 > buf.len() {
                break;
            }
            channels += u32::from_ne_bytes([buf[off], buf[off + 1], buf[off + 2], buf[off + 3]])
                as u64;
        }
        channels > 0
    }

    pub fn query_coreaudio() -> Option<(Vec<String>, String, String)> {
        let addr_devs = AudioObjectPropertyAddress {
            m_selector: K_AUDIO_HARDWARE_PROPERTY_DEVICES,
            m_scope: K_AUDIO_OBJECT_PROPERTY_SCOPE_GLOBAL,
            m_element: K_AUDIO_OBJECT_PROPERTY_ELEMENT_MAIN,
        };
        let mut size: u32 = 0;
        let status = unsafe {
            AudioObjectGetPropertyDataSize(
                K_AUDIO_OBJECT_SYSTEM_OBJECT,
                &addr_devs,
                0,
                std::ptr::null(),
                &mut size,
            )
        };
        if status != 0 || size == 0 {
            return None;
        }
        let count = (size as usize) / std::mem::size_of::<u32>();
        let mut dev_ids = vec![0u32; count];
        let status = unsafe {
            AudioObjectGetPropertyData(
                K_AUDIO_OBJECT_SYSTEM_OBJECT,
                &addr_devs,
                0,
                std::ptr::null(),
                &mut size,
                dev_ids.as_mut_ptr().cast::<c_void>(),
            )
        };
        if status != 0 {
            return None;
        }
        let actual_count = ((size as usize) / std::mem::size_of::<u32>()).min(dev_ids.len());
        let mut all_outputs = Vec::new();
        for &dev_id in &dev_ids[..actual_count] {
            if has_output_channels(dev_id) {
                if let Some(name) = device_name(dev_id) {
                    all_outputs.push(name);
                }
            }
        }

        let mut def_out: u32 = 0;
        let mut out_sz = std::mem::size_of::<u32>() as u32;
        let addr_out = AudioObjectPropertyAddress {
            m_selector: K_AUDIO_HARDWARE_PROPERTY_DEFAULT_OUTPUT_DEVICE,
            m_scope: K_AUDIO_OBJECT_PROPERTY_SCOPE_GLOBAL,
            m_element: K_AUDIO_OBJECT_PROPERTY_ELEMENT_MAIN,
        };
        let _ = unsafe {
            AudioObjectGetPropertyData(
                K_AUDIO_OBJECT_SYSTEM_OBJECT,
                &addr_out,
                0,
                std::ptr::null(),
                &mut out_sz,
                (&mut def_out as *mut u32).cast::<c_void>(),
            )
        };

        let mut def_in: u32 = 0;
        let mut in_sz = std::mem::size_of::<u32>() as u32;
        let addr_in = AudioObjectPropertyAddress {
            m_selector: K_AUDIO_HARDWARE_PROPERTY_DEFAULT_INPUT_DEVICE,
            m_scope: K_AUDIO_OBJECT_PROPERTY_SCOPE_GLOBAL,
            m_element: K_AUDIO_OBJECT_PROPERTY_ELEMENT_MAIN,
        };
        let _ = unsafe {
            AudioObjectGetPropertyData(
                K_AUDIO_OBJECT_SYSTEM_OBJECT,
                &addr_in,
                0,
                std::ptr::null(),
                &mut in_sz,
                (&mut def_in as *mut u32).cast::<c_void>(),
            )
        };

        let cur_output = device_name(def_out).unwrap_or_default();
        let cur_input = device_name(def_in).unwrap_or_default();
        Some((all_outputs, cur_output, cur_input))
    }
}

fn fetch_coreaudio_io_cli() -> (Vec<String>, String, String) {
    let sas = switch_audio_bin();
    thread::scope(|s| {
        let h1 = s.spawn(|| {
            let mut c1 = Command::new(&sas);
            c1.args(["-a", "-t", "output"]);
            if let Ok(p) = run_command_timeout(&mut c1, Duration::from_secs(2)) {
                if p.status.success() {
                    return String::from_utf8_lossy(&p.stdout)
                        .lines()
                        .map(|l| l.trim().to_string())
                        .filter(|l| !l.is_empty())
                        .collect::<Vec<_>>();
                }
            }
            Vec::new()
        });
        let h2 = s.spawn(|| {
            let mut c2 = Command::new(&sas);
            c2.args(["-c", "-t", "output"]);
            if let Ok(p) = run_command_timeout(&mut c2, Duration::from_secs(2)) {
                if p.status.success() {
                    return String::from_utf8_lossy(&p.stdout).trim().to_string();
                }
            }
            String::new()
        });
        let h3 = s.spawn(|| {
            let mut c3 = Command::new(&sas);
            c3.args(["-c", "-t", "input"]);
            if let Ok(p) = run_command_timeout(&mut c3, Duration::from_secs(2)) {
                if p.status.success() {
                    return String::from_utf8_lossy(&p.stdout).trim().to_string();
                }
            }
            String::new()
        });
        (h1.join().unwrap(), h2.join().unwrap(), h3.join().unwrap())
    })
}

fn build_coreaudio_io(
    all_outputs: Vec<String>,
    cur_output: String,
    cur_input: String,
) -> CoreAudioIo {
    let blackhole_installed = all_outputs.iter().any(|o| o == "BlackHole 2ch");
    let outputs: Vec<String> = all_outputs
        .into_iter()
        .filter(|o| !VIRTUAL_OUTPUT_NEEDLES.iter().any(|v| o.contains(v)))
        .collect();
    let in_low = cur_input.to_lowercase();
    let mic_locked = in_low.contains("macbook") || in_low.contains("built-in");

    CoreAudioIo {
        outputs,
        current_output: cur_output,
        current_input: cur_input,
        mic_locked,
        blackhole_installed,
    }
}

pub fn fetch_coreaudio_io() -> CoreAudioIo {
    #[cfg(target_os = "macos")]
    if let Some((all_outputs, cur_output, cur_input)) = coreaudio_ffi::query_coreaudio() {
        if !all_outputs.is_empty() || !cur_output.is_empty() {
            return build_coreaudio_io(all_outputs, cur_output, cur_input);
        }
    }
    let (all_outputs, cur_output, cur_input) = fetch_coreaudio_io_cli();
    build_coreaudio_io(all_outputs, cur_output, cur_input)
}

pub fn fetch_audio(force_bt: bool) -> Value {
    ensure_dirs();
    let (bt_devices, io, batteries_opt) = thread::scope(|s| {
        let h_bt = s.spawn(|| {
            cached_call("bt_devices", 15.0, force_bt, || {
                Ok::<_, ()>(fetch_bt_devices())
            })
            .unwrap()
        });
        let h_io = s.spawn(|| {
            cached_call("coreaudio_io", 15.0, force_bt, || {
                Ok::<_, ()>(fetch_coreaudio_io())
            })
            .unwrap()
        });
        let h_bat = s.spawn(|| {
            if force_bt {
                Some(
                    cached_call("bt_batteries", 15.0, true, || {
                        Ok::<_, ()>(fetch_bt_batteries())
                    })
                    .unwrap(),
                )
            } else {
                None
            }
        });
        (
            h_bt.join().unwrap(),
            h_io.join().unwrap(),
            h_bat.join().unwrap(),
        )
    });

    let batteries = match batteries_opt {
        Some(b) => b,
        None => {
            if bt_devices.iter().any(|d| d.connected) {
                cached_call("bt_batteries", 15.0, false, || {
                    Ok::<_, ()>(fetch_bt_batteries())
                })
                .unwrap()
            } else {
                HashMap::new()
            }
        }
    };
    let eq = load_eq_config();
    let eq_running = is_eq_running();
    let (mic_denied, eq_error) = read_eq_status();

    let mut enriched = Vec::with_capacity(bt_devices.len());
    for mut d in bt_devices {
        let dlow = d.name.to_lowercase();
        let mut pct = batteries.get(&dlow).copied();
        if pct.is_none() {
            for (bname, bpct) in &batteries {
                if dlow.contains(bname) || bname.contains(&dlow) {
                    pct = Some(*bpct);
                    break;
                }
            }
        }
        d.battery = pct;
        enriched.push(d);
    }

    let effective_output = if io.current_output == "BlackHole 2ch" && !eq.target_output.is_empty() {
        eq.target_output.clone()
    } else if io.current_output == "BlackHole 2ch" && !io.outputs.is_empty() {
        io.outputs[0].clone()
    } else if !io.current_output.is_empty() {
        io.current_output.clone()
    } else if !io.outputs.is_empty() {
        io.outputs[0].clone()
    } else {
        "Sin salida".to_string()
    };

    let eff_low = effective_output.to_lowercase();
    let active_bt = enriched
        .iter()
        .find(|d| d.connected && d.name.to_lowercase() == eff_low)
        .or_else(|| enriched.iter().find(|d| d.connected && d.battery.is_some()));
    let active_battery = active_bt.and_then(|d| d.battery);

    let eq_target = if eq.target_output.is_empty() {
        effective_output.clone()
    } else {
        eq.target_output.clone()
    };

    json!({
        "active_device": effective_output,
        "active_battery": active_battery,
        "bt_devices": enriched,
        "outputs": io.outputs,
        "current_output": effective_output,
        "current_input": io.current_input,
        "mic_locked": io.mic_locked,
        "blackhole_installed": io.blackhole_installed,
        "eq": {
            "enabled": eq.enabled,
            "running": eq_running,
            "preset": eq.preset,
            "bands": eq.bands,
            "custom1": eq.custom1,
            "custom2": eq.custom2,
            "target_output": eq_target,
            "mic_denied": mic_denied,
            "error": eq_error,
        },
        "finding": get_finding_mode(),
    })
}

// ── Action helpers (replacing inline python in actions.sh) ──────────────────
fn invalidate_audio_caches() {
    let dir = cache_dir();
    let _ = fs::remove_file(dir.join("coreaudio_io.json"));
    let _ = fs::remove_file(dir.join("audio.json"));
}

pub fn action_set_target_output(name: &str, only_if_exists: bool) {
    let running = is_eq_running();
    let path = eq_config_file();
    if !only_if_exists || path.exists() {
        let mut cfg = load_eq_config();
        cfg.target_output = name.to_string();
        save_eq_config(&cfg);
    }
    if !running {
        let sas = switch_audio_bin();
        let _ = Command::new(sas)
            .args(["-s", name, "-t", "output"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
    invalidate_audio_caches();
}

pub fn action_toggle_mic() {
    let sas = switch_audio_bin();
    let cur = Command::new(&sas)
        .args(["-c", "-t", "input"])
        .stdin(Stdio::null())
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .unwrap_or_default();
    let all_in: Vec<String> = Command::new(&sas)
        .args(["-a", "-t", "input"])
        .stdin(Stdio::null())
        .output()
        .map(|o| {
            String::from_utf8_lossy(&o.stdout)
                .lines()
                .map(|l| l.trim().to_string())
                .filter(|l| !l.is_empty())
                .collect()
        })
        .unwrap_or_default();

    let cur_low = cur.to_lowercase();
    let cur_is_mb = cur_low.contains("macbook") || cur_low.contains("built-in");
    let target = if cur_is_mb {
        all_in.into_iter().find(|dev| {
            let low = dev.to_lowercase();
            !low.contains("macbook")
                && !low.contains("built-in")
                && !low.contains("teams")
                && !low.contains("zoom")
                && !low.contains("blackhole")
                && !low.contains("parrot")
        })
    } else {
        all_in.into_iter().find(|dev| {
            let low = dev.to_lowercase();
            low.contains("macbook") || low.contains("built-in")
        })
    };

    if let Some(t) = target {
        let _ = Command::new(&sas)
            .args(["-s", &t, "-t", "input"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
    invalidate_audio_caches();
}

pub fn action_eq_preset(preset: &str) {
    let mut cfg = load_eq_config();
    let (final_preset, bands) = if preset == "Custom 1" {
        ("Custom 1".to_string(), cfg.custom1.clone())
    } else if preset == "Custom 2" {
        ("Custom 2".to_string(), cfg.custom2.clone())
    } else if let Some(b) = preset_bands(preset) {
        (preset.to_string(), b.to_vec())
    } else {
        (
            "Standard".to_string(),
            preset_bands("Standard").unwrap().to_vec(),
        )
    };
    cfg.preset = final_preset;
    cfg.bands = bands;
    save_eq_config(&cfg);
    let _ = fs::remove_file(cache_dir().join("audio.json"));
}

pub fn action_eq_bands(preset: &str, csv: &str) {
    let mut cfg = load_eq_config();
    let preset = if preset == "Custom 2" {
        "Custom 2"
    } else {
        "Custom 1"
    };
    let raw_vals: Vec<Value> = csv
        .split(',')
        .map(|s| Value::String(s.trim().to_string()))
        .collect();
    let bands = sanitize_bands(Some(&raw_vals), &cfg.bands);
    cfg.preset = preset.to_string();
    cfg.bands = bands.clone();
    if preset == "Custom 1" {
        cfg.custom1 = bands;
    } else {
        cfg.custom2 = bands;
    }
    save_eq_config(&cfg);
    let _ = fs::remove_file(cache_dir().join("audio.json"));
}

pub fn action_eq_toggle() -> &'static str {
    let mut cfg = load_eq_config();
    let io = fetch_coreaudio_io();
    let running = is_eq_running();

    if running || cfg.enabled {
        cfg.enabled = false;
        save_eq_config(&cfg);
        if let Ok(raw) = fs::read_to_string(eq_pid_file()) {
            if let Ok(pid) = raw.trim().parse::<i32>() {
                if pid > 0 {
                    unsafe {
                        libc::kill(pid, libc::SIGTERM);
                    }
                    for _ in 0..10 {
                        if !is_pid_alive(pid) {
                            break;
                        }
                        thread::sleep(Duration::from_millis(50));
                    }
                }
            }
        }
        let _ = Command::new("pkill")
            .args(["-TERM", "-f", "SequoiaEQ.app/Contents/MacOS/audio_eq_engine"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
        thread::sleep(Duration::from_millis(200));
        let io_after = fetch_coreaudio_io();
        if io_after.current_output == "BlackHole 2ch" {
            let restore = if !cfg.target_output.is_empty()
                && io_after.outputs.iter().any(|o| o == &cfg.target_output)
            {
                Some(cfg.target_output.clone())
            } else {
                io_after.outputs.first().cloned()
            };
            if let Some(r) = restore {
                let sas = switch_audio_bin();
                let _ = Command::new(sas)
                    .args(["-s", &r, "-t", "output"])
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .status();
            }
        }
        invalidate_audio_caches();
        "OFF"
    } else {
        if !io.blackhole_installed {
            return "NO_BH";
        }
        if !io.current_output.is_empty() && io.current_output != "BlackHole 2ch" {
            cfg.target_output = io.current_output;
        } else if let Some(first) = io.outputs.first() {
            cfg.target_output = first.clone();
        }
        cfg.enabled = true;
        save_eq_config(&cfg);
        invalidate_audio_caches();
        "ON"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_preset_bands_and_sanitize() {
        assert_eq!(preset_bands("Standard"), Some([0.0; 8]));
        assert!(preset_bands("Bass Boost").is_some());
        assert!(preset_bands("Clear Voice").is_some());
        assert!(preset_bands("Immersive").is_some());
        assert!(preset_bands("UnknownPreset").is_none());

        let fb = [1.0; 8];
        // None or wrong length falls back
        assert_eq!(sanitize_bands(None, &fb), vec![1.0; 8]);
        assert_eq!(sanitize_bands(Some(&[json!(2.0), json!(3.0)]), &fb), vec![1.0; 8]);

        // Clamps to [-12, 12], rounds to 1 decimal, parses strings, falls back per invalid element
        let raw = vec![
            json!(15.5),
            json!(-20.0),
            json!(" 3.46 "),
            json!("bad"),
            json!(0.0),
            json!(-1.24),
            json!(12.0),
            json!(-12.0),
        ];
        let cleaned = sanitize_bands(Some(&raw), &fb);
        assert_eq!(cleaned, vec![12.0, -12.0, 3.5, 1.0, 0.0, -1.2, 12.0, -12.0]);
    }

    #[test]
    fn test_parse_bt_entry() {
        let headset = json!({
            "WH-1000XM4 ": {
                "device_minorType": "Headset",
                "device_address": "AC:80:0A:A1:FA:95"
            }
        });
        let parsed = parse_bt_entry(&headset, true).unwrap();
        assert_eq!(parsed.name, "WH-1000XM4");
        assert_eq!(parsed.address, "AC:80:0A:A1:FA:95");
        assert_eq!(parsed.minor_type, "Headset");
        assert!(parsed.connected);
        assert_eq!(parsed.battery, None);

        // Recognized via A2DP service even if minor_type is empty
        let a2dp_only = json!({
            "DAC": {
                "device_minorType": "",
                "device_services": "A2DP Sink, AVRCP",
                "device_address": "11:22:33:44:55:66"
            }
        });
        let p2 = parse_bt_entry(&a2dp_only, false).unwrap();
        assert_eq!(p2.minor_type, "Audio");
        assert!(!p2.connected);

        // Non-audio device rejected
        let mouse = json!({
            "Magic Mouse": {
                "device_minorType": "Mouse",
                "device_address": "AA:BB:CC:DD:EE:FF"
            }
        });
        assert!(parse_bt_entry(&mouse, true).is_none());

        // Missing address rejected
        let no_addr = json!({
            "Ghost": {
                "device_minorType": "Speaker",
                "device_address": "   "
            }
        });
        assert!(parse_bt_entry(&no_addr, false).is_none());
    }

    #[test]
    fn test_parse_pmset_accps() {
        let sample = "\
Now drawing from 'Battery Power'
 -InternalBattery-0 (id=23658595)\t55%; discharging; 4:06 remaining present: true
 -WH-1000XM4 (id=12345)\t82%; discharging
 -AirPods Pro (id=99999)\t105%; charging
";
        let map = parse_pmset_accps(sample);
        assert!(!map.contains_key("internalbattery-0"));
        assert_eq!(map.get("wh-1000xm4"), Some(&82));
        assert_eq!(map.get("airpods pro"), Some(&100));
        assert!(parse_pmset_accps("").is_empty());
    }

    #[test]
    fn test_build_coreaudio_io_filters_virtual_and_detects_mic_lock() {
        let io = build_coreaudio_io(
            vec![
                "BlackHole 2ch".into(),
                "Bocinas de MacBook Air".into(),
                "Microsoft Teams Audio".into(),
                "ZoomAudioDevice".into(),
                "WH-1000XM4".into(),
            ],
            "Bocinas de MacBook Air".into(),
            "Micrófono de MacBook Air".into(),
        );
        assert!(io.blackhole_installed);
        assert_eq!(io.outputs, vec!["Bocinas de MacBook Air", "WH-1000XM4"]);
        assert!(io.mic_locked);

        let io_ext = build_coreaudio_io(
            vec!["Speakers".into()],
            "Speakers".into(),
            "USB Condenser Mic".into(),
        );
        assert!(!io_ext.blackhole_installed);
        assert!(!io_ext.mic_locked);
    }
}
