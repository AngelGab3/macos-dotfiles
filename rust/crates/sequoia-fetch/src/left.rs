use chrono::{DateTime, Datelike, Duration as ChronoDuration, Local, NaiveDate, NaiveDateTime, TimeZone, Utc};
use regex::Regex;
use sequoia_core::cache::{cached_call, now_unix_secs};
use sequoia_core::config::{cache_dir, ensure_dirs, expand_path, AppConfig};
use sequoia_core::lock::{self, SocialLockStatus};
#[cfg(target_os = "macos")]
use sequoia_core::macos::cfstring_to_string_and_release;
use sequoia_core::macos::{get_reading_mode, resolve_bin, run_command_timeout};
use sequoia_core::pomo;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::ffi::{CStr, CString};
use std::fs;
use std::net::{Ipv4Addr, UdpSocket};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub const SPANISH_DAYS: [&str; 7] = ["Lun", "Mar", "Mié", "Jue", "Vie", "Sáb", "Dom"];
pub const SPANISH_MONTHS: [&str; 12] = [
    "ene", "feb", "mar", "abr", "may", "jun", "jul", "ago", "sep", "oct", "nov", "dic",
];

pub fn round1(v: f64) -> f64 {
    (v * 10.0).round() / 10.0
}

pub fn round0(v: f64) -> f64 {
    v.round()
}

pub fn clock_json() -> Value {
    let now = Local::now();
    let wd = now.weekday().num_days_from_monday() as usize;
    let mon = (now.month() - 1) as usize;
    json!({
        "time": now.format("%H:%M").to_string(),
        "date": format!("{} {} {}", SPANISH_DAYS[wd], now.day(), SPANISH_MONTHS[mon]),
    })
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PomodoroWidget {
    pub state: String,
    pub running: bool,
    pub remaining: i64,
    pub remaining_fmt: String,
    pub cycles: i64,
    pub cycles_interval: i64,
    pub reading_mode: bool,
    pub social_lock: SocialLockStatus,
}

pub fn get_pomodoro() -> PomodoroWidget {
    let mut data = pomo::load_state();
    if data.running {
        let prev_state = data.state.clone();
        pomo::advance(&mut data, true);
        pomo::save_state(&data);
        if data.state != prev_state {
            pomo::spawn_social_lock_sync();
        }
    }

    let remaining = data.remaining.max(0);
    let mins = remaining / 60;
    let secs = remaining % 60;

    let lock_status = lock::compute_status();
    if lock_status.active != lock_status.watcher_running {
        pomo::spawn_social_lock_sync();
    }

    PomodoroWidget {
        state: data.state,
        running: data.running,
        remaining,
        remaining_fmt: format!("{:02}:{:02}", mins, secs),
        cycles: data.cycles,
        cycles_interval: data.cycles_interval,
        reading_mode: get_reading_mode(),
        social_lock: lock_status,
    }
}

fn day_label(d: NaiveDate, today: NaiveDate) -> String {
    let delta = (d - today).num_days();
    if delta == 0 {
        return "Hoy".to_string();
    }
    if delta == 1 {
        return "Mañana".to_string();
    }
    let wd = d.weekday().num_days_from_monday() as usize;
    let mon = (d.month() - 1) as usize;
    format!("{} {} {}", SPANISH_DAYS[wd], d.day(), SPANISH_MONTHS[mon])
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CalendarEvent {
    pub title: String,
    pub start: String,
    pub end: String,
    pub day_label: String,
    pub time_label: String,
    pub calendar: String,
    pub all_day: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CalendarPayload {
    pub events: Vec<CalendarEvent>,
    pub total_events: usize,
    pub source_label: String,
    pub notion_configured: bool,
    pub updated_at: String,
}

fn parse_ics_dt(raw: &str) -> Option<(NaiveDateTime, bool)> {
    let s = raw.trim();
    if s.len() == 8 && s.chars().all(|c| c.is_ascii_digit()) {
        let d = NaiveDate::parse_from_str(s, "%Y%m%d").ok()?;
        return Some((d.and_hms_opt(0, 0, 0)?, true));
    }
    if s.len() == 16 && s.ends_with('Z') {
        let naive = NaiveDateTime::parse_from_str(s, "%Y%m%dT%H%M%SZ").ok()?;
        let utc_dt = Utc.from_utc_datetime(&naive);
        let local_dt = utc_dt.with_timezone(&Local);
        return Some((local_dt.naive_local(), false));
    }
    if s.len() == 15 {
        let naive = NaiveDateTime::parse_from_str(s, "%Y%m%dT%H%M%S").ok()?;
        return Some((naive, false));
    }
    None
}

fn format_naive_iso(dt: NaiveDateTime) -> String {
    dt.format("%Y-%m-%dT%H:%M:%S").to_string()
}

fn fetch_ics_events(urls: &[String], start: NaiveDateTime, end: NaiveDateTime) -> Vec<CalendarEvent> {
    let mut events = Vec::new();
    let today = start.date();
    let unfold_re = Regex::new(r"\r?\n[ \t]").unwrap();
    let agent = ureq::AgentBuilder::new()
        .timeout(Duration::from_secs(8))
        .build();

    for url in urls {
        if url.trim().is_empty() {
            continue;
        }
        let Ok(resp) = agent
            .get(url)
            .set("User-Agent", "SequoiaWidgets/1.0")
            .call()
        else {
            continue;
        };
        let Ok(text) = resp.into_string() else {
            continue;
        };
        let unfolded = unfold_re.replace_all(&text, "");
        for block in unfolded.split("BEGIN:VEVENT").skip(1) {
            let body = block.split("END:VEVENT").next().unwrap_or("");
            let mut summary = String::new();
            let mut dtstart_raw = String::new();
            let mut dtend_raw = String::new();
            for line in body.lines() {
                if let Some(rest) = line.strip_prefix("SUMMARY:") {
                    summary = rest
                        .replace("\\,", ",")
                        .replace("\\;", ";")
                        .trim()
                        .to_string();
                } else if line.starts_with("DTSTART") {
                    if let Some((_, val)) = line.split_once(':') {
                        dtstart_raw = val.trim().to_string();
                    }
                } else if line.starts_with("DTEND") {
                    if let Some((_, val)) = line.split_once(':') {
                        dtend_raw = val.trim().to_string();
                    }
                }
            }
            if summary.is_empty() {
                continue;
            }
            let Some((ev_start, all_day)) = parse_ics_dt(&dtstart_raw) else {
                continue;
            };
            if ev_start < start || ev_start > end {
                continue;
            }
            let ev_end = if !dtend_raw.is_empty() {
                parse_ics_dt(&dtend_raw).map(|(dt, _)| format_naive_iso(dt))
            } else {
                None
            };
            events.push(CalendarEvent {
                title: summary,
                start: format_naive_iso(ev_start),
                end: ev_end.unwrap_or_default(),
                day_label: day_label(ev_start.date(), today),
                time_label: if all_day {
                    "Todo el día".to_string()
                } else {
                    ev_start.format("%H:%M").to_string()
                },
                calendar: "ICS".to_string(),
                all_day,
            });
        }
    }
    events
}

fn fetch_notion_db_events(
    token: &str,
    db_id: &str,
    start: NaiveDateTime,
    end: NaiveDateTime,
) -> Vec<CalendarEvent> {
    if token.is_empty() || db_id.is_empty() {
        return Vec::new();
    }
    let url = format!("https://api.notion.com/v1/databases/{}/query", db_id);
    let agent = ureq::AgentBuilder::new()
        .timeout(Duration::from_secs(8))
        .build();
    let Ok(resp) = agent
        .post(&url)
        .set("Authorization", &format!("Bearer {}", token))
        .set("Notion-Version", "2022-06-28")
        .set("Content-Type", "application/json")
        .send_json(json!({"page_size": 25}))
    else {
        return Vec::new();
    };
    let Ok(data) = resp.into_json::<Value>() else {
        return Vec::new();
    };

    let mut events = Vec::new();
    let today = start.date();
    let Some(results) = data.get("results").and_then(|v| v.as_array()) else {
        return events;
    };

    for page in results {
        let Some(props) = page.get("properties").and_then(|v| v.as_object()) else {
            continue;
        };
        let mut title = String::new();
        let mut date_str = String::new();
        for pval in props.values() {
            let ptype = pval.get("type").and_then(|v| v.as_str()).unwrap_or("");
            if ptype == "title" && title.is_empty() {
                if let Some(arr) = pval.get("title").and_then(|v| v.as_array()) {
                    for t in arr {
                        if let Some(pt) = t.get("plain_text").and_then(|v| v.as_str()) {
                            title.push_str(pt);
                        }
                    }
                }
            } else if ptype == "date" && date_str.is_empty() {
                if let Some(s) = pval
                    .get("date")
                    .and_then(|d| d.get("start"))
                    .and_then(|v| v.as_str())
                {
                    date_str = s.to_string();
                }
            }
        }
        if title.is_empty() || date_str.is_empty() {
            continue;
        }
        let all_day = date_str.len() == 10;
        let ev_start = if all_day {
            NaiveDate::parse_from_str(&date_str, "%Y-%m-%d")
                .ok()
                .and_then(|d| d.and_hms_opt(0, 0, 0))
        } else if let Ok(fixed) = DateTime::parse_from_rfc3339(&date_str) {
            Some(fixed.with_timezone(&Local).naive_local())
        } else {
            NaiveDateTime::parse_from_str(&date_str, "%Y-%m-%dT%H:%M:%S").ok()
        };
        let Some(ev_start) = ev_start else {
            continue;
        };
        if ev_start >= start && ev_start <= end {
            events.push(CalendarEvent {
                title,
                start: format_naive_iso(ev_start),
                end: String::new(),
                day_label: day_label(ev_start.date(), today),
                time_label: if all_day {
                    "Todo el día".to_string()
                } else {
                    ev_start.format("%H:%M").to_string()
                },
                calendar: "Notion".to_string(),
                all_day,
            });
        }
    }
    events
}

fn fetch_macos_calendar(excluded: &[String], days_ahead: i64) -> Vec<CalendarEvent> {
    let excl_items: Vec<String> = excluded
        .iter()
        .map(|name| format!("\"{}\"", name.replace('"', "\\\"")))
        .collect();
    let script = format!(
        r#"
set nowDate to (current date)
set startDate to nowDate - (time of nowDate)
set endDate to startDate + ({} * days)
set outList to {{}}
set excludedCals to {{{}}}
tell application "Calendar"
    repeat with c in calendars
        set calName to name of c
        if calName is not in excludedCals then
            try
                set evs to (every event of c whose start date ≥ startDate and start date ≤ endDate)
                repeat with e in evs
                    set end of outList to (calName & "||" & (summary of e) & "||" & ((start date of e) as «class isot» as string) & "||" & ((end date of e) as «class isot» as string))
                end repeat
            end try
        end if
    end repeat
end tell
set AppleScript's text item delimiters to linefeed
return outList as text
"#,
        days_ahead,
        excl_items.join(", ")
    );

    let mut cmd = Command::new("osascript");
    cmd.args(["-e", &script]);
    let Ok(proc) = run_command_timeout(&mut cmd, Duration::from_secs(6)) else {
        return Vec::new();
    };
    if !proc.status.success() {
        return Vec::new();
    }

    let stdout = String::from_utf8_lossy(&proc.stdout);
    let today = Local::now().date_naive();
    let mut events = Vec::new();

    for line in stdout.lines() {
        let parts: Vec<&str> = line.split("||").collect();
        if parts.len() < 4 {
            continue;
        }
        let cal_name = parts[0].trim();
        let summary = parts[1].trim();
        let start_raw = parts[2].trim();
        let end_raw = parts[3].trim();
        if summary.is_empty() {
            continue;
        }
        let Ok(ev_start) = NaiveDateTime::parse_from_str(start_raw, "%Y-%m-%dT%H:%M:%S") else {
            continue;
        };
        let ev_end = if end_raw.is_empty() {
            None
        } else {
            NaiveDateTime::parse_from_str(end_raw, "%Y-%m-%dT%H:%M:%S").ok()
        };
        let all_day = ev_start.format("%H:%M").to_string() == "00:00"
            && ev_end
                .map(|e| (e - ev_start).num_seconds() >= 86390)
                .unwrap_or(false);
        events.push(CalendarEvent {
            title: summary.to_string(),
            start: format_naive_iso(ev_start),
            end: ev_end.map(format_naive_iso).unwrap_or_default(),
            day_label: day_label(ev_start.date(), today),
            time_label: if all_day {
                "Todo el día".to_string()
            } else {
                ev_start.format("%H:%M").to_string()
            },
            calendar: cal_name.to_string(),
            all_day,
        });
    }
    events
}

pub fn fetch_calendar(cfg: &AppConfig) -> CalendarPayload {
    let now = Local::now();
    let start = now
        .date_naive()
        .and_hms_opt(0, 0, 0)
        .unwrap_or_else(|| now.naive_local());
    let end = start + ChronoDuration::days(5);
    let mut events = Vec::new();
    let mut sources = Vec::new();

    if !cfg.ics_urls.is_empty() {
        events.extend(fetch_ics_events(&cfg.ics_urls, start, end));
        sources.push("ICS");
    }
    if !cfg.notion_token.is_empty() && !cfg.notion_database_id.is_empty() {
        events.extend(fetch_notion_db_events(
            &cfg.notion_token,
            &cfg.notion_database_id,
            start,
            end,
        ));
        sources.push("Notion API");
    }
    events.extend(fetch_macos_calendar(&cfg.excluded_calendars, 5));
    sources.push("Calendar");

    events.sort_by(|a, b| a.start.cmp(&b.start));
    let mut seen: HashSet<(String, String)> = HashSet::new();
    let mut unique: Vec<CalendarEvent> = Vec::new();
    for ev in events {
        let prefix: String = ev.start.chars().take(16).collect();
        let key = (ev.title.to_lowercase(), prefix);
        if seen.insert(key) {
            unique.push(ev);
        }
    }
    let total_events = unique.len();
    unique.truncate(5);

    CalendarPayload {
        events: unique,
        total_events,
        source_label: sources.join(" · "),
        notion_configured: !cfg.ics_urls.is_empty()
            || (!cfg.notion_token.is_empty() && !cfg.notion_database_id.is_empty()),
        updated_at: now.format("%H:%M").to_string(),
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TaskItem {
    pub text: String,
    pub file: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TasksPayload {
    pub open: Vec<TaskItem>,
    pub open_total: usize,
    pub done_count: usize,
    pub active_file: String,
}

fn sorted_md_files(dir: &Path) -> Vec<PathBuf> {
    let Ok(rd) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut list: Vec<(SystemTime, PathBuf)> = rd
        .flatten()
        .filter_map(|e| {
            let p = e.path();
            if p.extension().and_then(|s| s.to_str()) == Some("md") {
                let mt = e
                    .metadata()
                    .and_then(|m| m.modified())
                    .unwrap_or(UNIX_EPOCH);
                Some((mt, p))
            } else {
                None
            }
        })
        .collect();
    list.sort_by_key(|a| std::cmp::Reverse(a.0));
    list.into_iter().map(|(_, p)| p).collect()
}

pub fn fetch_tasks(cfg: &AppConfig) -> TasksPayload {
    let notes_dir = expand_path(&cfg.notes_dir);
    let notes_root = expand_path(&cfg.notes_root);
    let mut active_file = notes_dir
        .join(format!("{}.md", Local::now().format("%Y-%m-%d")))
        .to_string_lossy()
        .into_owned();

    let mut candidates: Vec<PathBuf> = Vec::new();
    if notes_dir.is_dir() {
        let mds = sorted_md_files(&notes_dir);
        if let Some(first) = mds.first() {
            active_file = first.to_string_lossy().into_owned();
        }
        candidates.extend(mds.into_iter().take(3));
    }
    if notes_root.is_dir() {
        candidates.extend(sorted_md_files(&notes_root).into_iter().take(3));
    }

    let todo_re = Regex::new(r"^\s*[-*]\s+\[\s\]\s+(.+)$").unwrap();
    let done_re = Regex::new(r"^\s*[-*]\s+\[[xX]\]\s+(.+)$").unwrap();
    let mut open_tasks: Vec<TaskItem> = Vec::new();
    let mut done_count = 0usize;

    for path in candidates {
        let Ok(text) = fs::read_to_string(&path) else {
            continue;
        };
        let fname = path
            .file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        for line in text.lines() {
            if let Some(caps) = todo_re.captures(line) {
                open_tasks.push(TaskItem {
                    text: caps[1].trim().to_string(),
                    file: fname.clone(),
                });
            } else if done_re.is_match(line) {
                done_count += 1;
            }
        }
    }

    let open_total = open_tasks.len();
    open_tasks.truncate(5);
    TasksPayload {
        open: open_tasks,
        open_total,
        done_count,
        active_file,
    }
}

#[cfg(target_os = "macos")]
#[link(name = "CoreMIDI", kind = "framework")]
extern "C" {
    fn MIDIGetNumberOfSources() -> usize;
    fn MIDIGetSource(source_index: usize) -> u32;
    fn MIDIObjectGetStringProperty(
        obj: u32,
        property_id: *const std::ffi::c_void,
        str_out: *mut *const std::ffi::c_void,
    ) -> i32;
    static kMIDIPropertyDisplayName: *const std::ffi::c_void;
}

#[cfg(target_os = "macos")]
#[link(name = "IOKit", kind = "framework")]
extern "C" {
    fn IOServiceMatching(name: *const std::os::raw::c_char) -> *mut std::ffi::c_void;
    fn IOServiceGetMatchingServices(
        main_port: u32,
        matching: *mut std::ffi::c_void,
        existing: *mut u32,
    ) -> i32;
    fn IOIteratorNext(iterator: u32) -> u32;
    fn IORegistryEntryCreateCFProperty(
        entry: u32,
        key: *const std::ffi::c_void,
        allocator: *const std::ffi::c_void,
        options: u32,
    ) -> *const std::ffi::c_void;
    fn IOObjectRelease(object: u32) -> i32;
}

#[cfg(target_os = "macos")]
#[link(name = "CoreFoundation", kind = "framework")]
extern "C" {
    fn CFStringCreateWithCString(
        alloc: *const std::ffi::c_void,
        c_str: *const std::os::raw::c_char,
        encoding: u32,
    ) -> *const std::ffi::c_void;
    fn CFGetTypeID(cf: *const std::ffi::c_void) -> usize;
    fn CFNumberGetTypeID() -> usize;
    fn CFNumberGetValue(
        number: *const std::ffi::c_void,
        the_type: isize,
        value_ptr: *mut std::ffi::c_void,
    ) -> u8;
    fn CFRelease(cf: *const std::ffi::c_void);
}

/// Fast (~0.04 ms) IOKit check for attached USB MIDI Streaming interfaces
/// (USB Audio Class = 1, MIDIStreaming SubClass = 3) without waking `MIDIServer`.
#[cfg(target_os = "macos")]
fn has_usb_midi_interface() -> bool {
    const K_IO_MAIN_PORT_DEFAULT: u32 = 0;
    const K_CF_STRING_ENCODING_UTF8: u32 = 0x0800_0100;
    const K_CF_NUMBER_SINT32_TYPE: isize = 3;

    let key_cls_c = CString::new("bInterfaceClass").unwrap();
    let key_sub_c = CString::new("bInterfaceSubClass").unwrap();
    // SAFETY: Valid NUL-terminated C strings; released unconditionally below.
    let key_cls = unsafe {
        CFStringCreateWithCString(
            std::ptr::null(),
            key_cls_c.as_ptr(),
            K_CF_STRING_ENCODING_UTF8,
        )
    };
    let key_sub = unsafe {
        CFStringCreateWithCString(
            std::ptr::null(),
            key_sub_c.as_ptr(),
            K_CF_STRING_ENCODING_UTF8,
        )
    };
    if key_cls.is_null() || key_sub.is_null() {
        unsafe {
            if !key_cls.is_null() {
                CFRelease(key_cls);
            }
            if !key_sub.is_null() {
                CFRelease(key_sub);
            }
        }
        return false;
    }

    let num_type_id = unsafe { CFNumberGetTypeID() };
    let mut found = false;

    for class_name in ["IOUSBHostInterface", "IOUSBInterface"] {
        if found {
            break;
        }
        let cname = CString::new(class_name).unwrap();
        let matching = unsafe { IOServiceMatching(cname.as_ptr()) };
        if matching.is_null() {
            continue;
        }
        let mut iter: u32 = 0;
        // IOServiceGetMatchingServices consumes one reference to `matching`.
        let kr =
            unsafe { IOServiceGetMatchingServices(K_IO_MAIN_PORT_DEFAULT, matching, &mut iter) };
        if kr != 0 || iter == 0 {
            continue;
        }
        loop {
            let svc = unsafe { IOIteratorNext(iter) };
            if svc == 0 {
                break;
            }
            let cls_cf =
                unsafe { IORegistryEntryCreateCFProperty(svc, key_cls, std::ptr::null(), 0) };
            let sub_cf =
                unsafe { IORegistryEntryCreateCFProperty(svc, key_sub, std::ptr::null(), 0) };
            let mut cls_val: i32 = 0;
            let mut sub_val: i32 = 0;
            let cls_ok = !cls_cf.is_null()
                && unsafe { CFGetTypeID(cls_cf) } == num_type_id
                && unsafe {
                    CFNumberGetValue(
                        cls_cf,
                        K_CF_NUMBER_SINT32_TYPE,
                        (&mut cls_val as *mut i32).cast::<std::ffi::c_void>(),
                    )
                } != 0;
            let sub_ok = !sub_cf.is_null()
                && unsafe { CFGetTypeID(sub_cf) } == num_type_id
                && unsafe {
                    CFNumberGetValue(
                        sub_cf,
                        K_CF_NUMBER_SINT32_TYPE,
                        (&mut sub_val as *mut i32).cast::<std::ffi::c_void>(),
                    )
                } != 0;
            unsafe {
                if !cls_cf.is_null() {
                    CFRelease(cls_cf);
                }
                if !sub_cf.is_null() {
                    CFRelease(sub_cf);
                }
                IOObjectRelease(svc);
            }
            if cls_ok && sub_ok && cls_val == 1 && sub_val == 3 {
                found = true;
                break;
            }
        }
        unsafe {
            IOObjectRelease(iter);
        }
    }

    unsafe {
        CFRelease(key_cls);
        CFRelease(key_sub);
    }
    found
}

#[cfg(not(target_os = "macos"))]
fn has_usb_midi_interface() -> bool {
    false
}

#[cfg(target_os = "macos")]
fn get_midi_devices() -> Vec<String> {
    let mut devices = Vec::new();
    // SAFETY: CoreMIDI source enumeration with retained CFString released via helper.
    let count = unsafe { MIDIGetNumberOfSources() };
    for i in 0..count {
        let endpoint = unsafe { MIDIGetSource(i) };
        let mut prop: *const std::ffi::c_void = std::ptr::null();
        let status = unsafe {
            MIDIObjectGetStringProperty(endpoint, kMIDIPropertyDisplayName, &mut prop)
        };
        if status == 0 && !prop.is_null() {
            if let Some(name) = unsafe { cfstring_to_string_and_release(prop) } {
                let trimmed = name.trim().to_string();
                if !trimmed.is_empty() && !devices.contains(&trimmed) {
                    devices.push(trimmed);
                }
            }
        }
    }
    devices
}

#[cfg(not(target_os = "macos"))]
fn get_midi_devices() -> Vec<String> {
    Vec::new()
}

fn get_serial_ports() -> Vec<String> {
    let Ok(rd) = fs::read_dir("/dev") else {
        return Vec::new();
    };
    let mut ports: Vec<String> = Vec::new();
    for entry in rd.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with("cu.usb")
            || name.starts_with("cu.SLAB")
            || name.starts_with("cu.wchusbserial")
        {
            let clean = name.replacen("cu.", "", 1);
            if !ports.contains(&clean) {
                ports.push(clean);
            }
        }
    }
    ports.sort();
    ports
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NetworkInfo {
    pub ip: String,
    pub iface: String,
    pub dev: String,
}

fn is_ipv4(s: &str) -> bool {
    let parts: Vec<&str> = s.split('.').collect();
    parts.len() == 4
        && parts
            .iter()
            .all(|p| !p.is_empty() && p.len() <= 3 && p.parse::<u8>().is_ok())
}

#[cfg(unix)]
fn collect_ipv4_ifaces() -> HashMap<String, String> {
    let mut map = HashMap::new();
    let mut addrs: *mut libc::ifaddrs = std::ptr::null_mut();
    // SAFETY: Standard POSIX getifaddrs; freed unconditionally with freeifaddrs below.
    if unsafe { libc::getifaddrs(&mut addrs) } != 0 || addrs.is_null() {
        return map;
    }
    let mut cur = addrs;
    while !cur.is_null() {
        let ifa = unsafe { &*cur };
        if !ifa.ifa_name.is_null() && !ifa.ifa_addr.is_null() {
            let flags = ifa.ifa_flags as i32;
            let is_up = (flags & libc::IFF_UP) != 0;
            let is_loopback = (flags & libc::IFF_LOOPBACK) != 0;
            let sa_family = unsafe { (*ifa.ifa_addr).sa_family as i32 };
            if is_up && !is_loopback && sa_family == libc::AF_INET {
                let name = unsafe { CStr::from_ptr(ifa.ifa_name) }
                    .to_string_lossy()
                    .into_owned();
                let sin = unsafe { &*(ifa.ifa_addr as *const libc::sockaddr_in) };
                let ip = Ipv4Addr::from(sin.sin_addr.s_addr.to_ne_bytes()).to_string();
                if is_ipv4(&ip) {
                    map.entry(name).or_insert(ip);
                }
            }
        }
        cur = ifa.ifa_next;
    }
    unsafe { libc::freeifaddrs(addrs) };
    map
}

fn get_network_ip() -> NetworkInfo {
    let iface_map = collect_ipv4_ifaces();
    let ifaces = [
        ("en0", "Wi-Fi"),
        ("en1", "LAN"),
        ("en2", "LAN"),
        ("en3", "LAN"),
        ("en4", "LAN"),
        ("en5", "LAN"),
    ];
    for (iface, label) in ifaces {
        if let Some(ip) = iface_map.get(iface) {
            return NetworkInfo {
                ip: ip.clone(),
                iface: label.to_string(),
                dev: iface.to_string(),
            };
        }
    }

    if let Ok(sock) = UdpSocket::bind("0.0.0.0:0") {
        let _ = sock.set_read_timeout(Some(Duration::from_millis(500)));
        if sock.connect("1.1.1.1:80").is_ok() {
            if let Ok(addr) = sock.local_addr() {
                let ip = addr.ip().to_string();
                if !ip.is_empty() && !ip.starts_with("127.") {
                    let dev = iface_map
                        .iter()
                        .find(|(_, v)| *v == &ip)
                        .map(|(k, _)| k.clone())
                        .unwrap_or_default();
                    return NetworkInfo {
                        ip,
                        iface: "Red".to_string(),
                        dev,
                    };
                }
            }
        }
    }

    NetworkInfo {
        ip: String::new(),
        iface: "Sin red".to_string(),
        dev: String::new(),
    }
}

fn fmt_rate(bps: f64) -> String {
    if bps < 1024.0 {
        format!("{} B/s", bps.round() as i64)
    } else if bps < 1024.0 * 10.0 {
        format!("{:.1} KB/s", bps / 1024.0)
    } else if bps < 1024.0 * 1024.0 {
        format!("{:.0} KB/s", bps / 1024.0)
    } else {
        format!("{:.1} MB/s", bps / (1024.0 * 1024.0))
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NetSpeed {
    pub rx_bps: f64,
    pub tx_bps: f64,
    pub rx_text: String,
    pub tx_text: String,
    pub speedtest: Value,
}

#[cfg(target_os = "macos")]
fn get_iface_bytes(dev: &str) -> Option<(u64, u64)> {
    // Verified macOS SDK constants/offsets for `if_msghdr2` + `if_data64`:
    // NET_RT_IFLIST2 = 6, RTM_IFINFO2 = 18, sizeof(if_msghdr2) = 160,
    // ifm_msglen @ 0 (u16), ifm_type @ 3 (u8), ifm_index @ 12 (u16),
    // ifm_data @ 32, ifi_ibytes @ 32+64=96 (u64), ifi_obytes @ 32+72=104 (u64).
    const NET_RT_IFLIST2: libc::c_int = 6;
    const RTM_IFINFO2: u8 = 18;
    const IF_MSGHDR2_MIN: usize = 160;

    let cdev = CString::new(dev).ok()?;
    let if_idx = unsafe { libc::if_nametoindex(cdev.as_ptr()) };
    if if_idx == 0 {
        return None;
    }

    let mut mib: [libc::c_int; 6] = [
        libc::CTL_NET,
        libc::PF_ROUTE,
        0,
        0,
        NET_RT_IFLIST2,
        if_idx as libc::c_int,
    ];
    let mut len: usize = 0;
    if unsafe {
        libc::sysctl(
            mib.as_mut_ptr(),
            mib.len() as libc::c_uint,
            std::ptr::null_mut(),
            &mut len,
            std::ptr::null_mut(),
            0,
        )
    } != 0
        || len == 0
    {
        return None;
    }

    // Over-allocate slightly so an interface change between calls does not trigger ENOMEM.
    len += 512;
    let mut buf = vec![0u8; len];
    if unsafe {
        libc::sysctl(
            mib.as_mut_ptr(),
            mib.len() as libc::c_uint,
            buf.as_mut_ptr() as *mut libc::c_void,
            &mut len,
            std::ptr::null_mut(),
            0,
        )
    } != 0
    {
        return None;
    }

    let mut off = 0usize;
    while off + 4 <= len {
        let msglen = u16::from_ne_bytes([buf[off], buf[off + 1]]) as usize;
        if msglen == 0 || off + msglen > len {
            break;
        }
        let msg_type = buf[off + 3];
        if msg_type == RTM_IFINFO2 && msglen >= IF_MSGHDR2_MIN {
            let idx = u16::from_ne_bytes([buf[off + 12], buf[off + 13]]) as u32;
            if idx == if_idx {
                let ib = u64::from_ne_bytes(buf[off + 96..off + 104].try_into().ok()?);
                let ob = u64::from_ne_bytes(buf[off + 104..off + 112].try_into().ok()?);
                return Some((ib, ob));
            }
        }
        off += msglen;
    }
    None
}

#[cfg(not(target_os = "macos"))]
fn get_iface_bytes(_dev: &str) -> Option<(u64, u64)> {
    None
}

fn get_network_speed(dev: &str) -> NetSpeed {
    ensure_dirs();
    let mut rx_bps = 0.0;
    let mut tx_bps = 0.0;
    let now = now_unix_secs();

    if !dev.is_empty() {
        if let Some((ib, ob)) = get_iface_bytes(dev) {
            let rate_file = cache_dir().join("net_rate.json");
            if let Ok(raw) = fs::read_to_string(&rate_file) {
                if let Ok(prev) = serde_json::from_str::<Value>(&raw) {
                    if prev.get("dev").and_then(|v| v.as_str()) == Some(dev) {
                        let dt_sec = now - prev.get("ts").and_then(|v| v.as_f64()).unwrap_or(0.0);
                        let prev_rx = prev.get("rx").and_then(|v| v.as_u64()).unwrap_or(0);
                        let prev_tx = prev.get("tx").and_then(|v| v.as_u64()).unwrap_or(0);
                        if (0.5..=120.0).contains(&dt_sec) && ib >= prev_rx && ob >= prev_tx {
                            rx_bps = (ib - prev_rx) as f64 / dt_sec;
                            tx_bps = (ob - prev_tx) as f64 / dt_sec;
                        }
                    }
                }
            }
            let _ = fs::write(
                &rate_file,
                json!({"ts": now, "dev": dev, "rx": ib, "tx": ob}).to_string(),
            );
        }
    }

    let mut speedtest_data = json!({});
    let st_file = cache_dir().join("speedtest.json");
    if let Ok(raw) = fs::read_to_string(&st_file) {
        if let Ok(mut v) = serde_json::from_str::<Value>(&raw) {
            if let Some(obj) = v.as_object_mut() {
                let running = obj
                    .get("running")
                    .and_then(|x| x.as_bool())
                    .unwrap_or(false);
                let started = obj
                    .get("started_at")
                    .and_then(|x| x.as_f64())
                    .unwrap_or(0.0);
                if running && (now - started) > 45.0 {
                    obj.insert("running".to_string(), Value::Bool(false));
                }
                speedtest_data = v;
            }
        }
    }

    NetSpeed {
        rx_bps: round1(rx_bps),
        tx_bps: round1(tx_bps),
        rx_text: fmt_rate(rx_bps),
        tx_text: fmt_rate(tx_bps),
        speedtest: speedtest_data,
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DiskInfo {
    pub used_gb: f64,
    pub total_gb: f64,
    pub free_gb: f64,
    pub pct: i64,
}

fn get_disk() -> DiskInfo {
    let root = CString::new("/").unwrap();
    let mut st: libc::statvfs = unsafe { std::mem::zeroed() };
    let rc = unsafe { libc::statvfs(root.as_ptr(), &mut st) };
    if rc != 0 || st.f_blocks == 0 {
        return DiskInfo {
            used_gb: 0.0,
            total_gb: 0.0,
            free_gb: 0.0,
            pct: 0,
        };
    }
    let frsize = st.f_frsize as f64;
    let total = (st.f_blocks as f64) * frsize;
    let free = (st.f_bavail as f64) * frsize;
    let used = (st.f_blocks.saturating_sub(st.f_bfree) as f64) * frsize;
    let gib = (1024.0_f64).powi(3);
    let pct = if total > 0.0 {
        ((used / total) * 100.0).round() as i64
    } else {
        0
    };
    DiskInfo {
        used_gb: round1(used / gib),
        total_gb: round0(total / gib),
        free_gb: round1(free / gib),
        pct,
    }
}

fn update_metrics_history(cpu_pct: f64, mem_pct: i64) -> (Vec<f64>, Vec<i64>) {
    ensure_dirs();
    let hist_file = cache_dir().join("metrics_history.json");
    let mut cpu_hist: Vec<f64> = Vec::new();
    let mut mem_hist: Vec<i64> = Vec::new();
    if let Ok(raw) = fs::read_to_string(&hist_file) {
        if let Ok(v) = serde_json::from_str::<Value>(&raw) {
            if let Some(arr) = v.get("cpu").and_then(|x| x.as_array()) {
                cpu_hist = arr.iter().filter_map(|x| x.as_f64()).collect();
            }
            if let Some(arr) = v.get("mem").and_then(|x| x.as_array()) {
                mem_hist = arr
                    .iter()
                    .filter_map(|x| x.as_i64().or_else(|| x.as_f64().map(|f| f as i64)))
                    .collect();
            }
        }
    }
    if cpu_hist.is_empty() {
        cpu_hist = vec![cpu_pct; 6];
    }
    if mem_hist.is_empty() {
        mem_hist = vec![mem_pct; 6];
    }
    cpu_hist.push(cpu_pct);
    mem_hist.push(mem_pct);
    if cpu_hist.len() > 24 {
        cpu_hist = cpu_hist.split_off(cpu_hist.len() - 24);
    }
    if mem_hist.len() > 24 {
        mem_hist = mem_hist.split_off(mem_hist.len() - 24);
    }
    let _ = fs::write(
        &hist_file,
        json!({"cpu": cpu_hist, "mem": mem_hist}).to_string(),
    );
    (cpu_hist, mem_hist)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ComputeInfo {
    pub cpu_pct: f64,
    pub mem_used_gb: f64,
    pub mem_total_gb: f64,
    pub mem_pct: i64,
    pub swap_used_mb: f64,
    pub swap_total_mb: f64,
    pub swap_pct: i64,
    pub uptime: String,
    #[serde(default)]
    pub cpu_temp_c: Option<f64>,
    #[serde(default)]
    pub gpu_temp_c: Option<f64>,
    #[serde(default)]
    pub battery_temp_c: Option<f64>,
    pub cpu_history: Vec<f64>,
    pub mem_history: Vec<i64>,
    pub active_tools: Vec<String>,
}

fn format_uptime(elapsed: i64) -> String {
    let elapsed = elapsed.max(0);
    let days = elapsed / 86400;
    let rem = elapsed % 86400;
    let hours = rem / 3600;
    let mins = (rem % 3600) / 60;
    if days > 0 {
        format!("{}d {}h", days, hours)
    } else if hours > 0 {
        format!("{}h {}m", hours, mins)
    } else {
        format!("{}m", mins)
    }
}

#[cfg(target_os = "macos")]
#[repr(C)]
#[derive(Clone, Copy)]
struct XswUsage {
    xsu_total: u64,
    xsu_avail: u64,
    xsu_used: u64,
    xsu_pagesize: u32,
    xsu_encrypted: u32,
}

#[cfg(target_os = "macos")]
extern "C" {
    fn mach_host_self() -> u32;
    static mach_task_self_: u32;
    fn mach_port_deallocate(task: u32, name: u32) -> i32;
    fn host_statistics64(
        host_priv: u32,
        flavor: i32,
        host_info64_out: *mut i32,
        host_info64_out_cnt: *mut u32,
    ) -> i32;
    fn proc_pidinfo(
        pid: i32,
        flavor: i32,
        arg: u64,
        buffer: *mut libc::c_void,
        buffersize: i32,
    ) -> i32;
}

#[cfg(target_os = "macos")]
fn sysctl_struct<T: Copy>(name: &str) -> Option<T> {
    let cname = CString::new(name).ok()?;
    let mut val = std::mem::MaybeUninit::<T>::zeroed();
    let mut size = std::mem::size_of::<T>();
    // SAFETY: sysctlbyname writes at most `size` bytes into `val`.
    let rc = unsafe {
        libc::sysctlbyname(
            cname.as_ptr(),
            val.as_mut_ptr() as *mut libc::c_void,
            &mut size,
            std::ptr::null_mut(),
            0,
        )
    };
    if rc == 0 && size == std::mem::size_of::<T>() {
        Some(unsafe { val.assume_init() })
    } else {
        None
    }
}

#[cfg(target_os = "macos")]
fn get_vm_used_bytes() -> Option<u64> {
    // Verified macOS SDK constants/offsets for `vm_statistics64_data_t`:
    // HOST_VM_INFO64 = 4, HOST_VM_INFO64_COUNT = 104 (416 bytes),
    // active_count @ 4 (u32 -> [1]), wire_count @ 12 (u32 -> [3]),
    // compressor_page_count @ 128 (u32 -> [32]).
    const HOST_VM_INFO64: i32 = 4;
    const HOST_VM_INFO64_COUNT: u32 = 104;

    let mut vm_raw = [0u32; HOST_VM_INFO64_COUNT as usize];
    let mut count = HOST_VM_INFO64_COUNT;
    let host = unsafe { mach_host_self() };
    let kr = unsafe {
        host_statistics64(
            host,
            HOST_VM_INFO64,
            vm_raw.as_mut_ptr() as *mut i32,
            &mut count,
        )
    };
    unsafe {
        mach_port_deallocate(mach_task_self_, host);
    }
    if kr != 0 {
        return None;
    }
    let page_size = unsafe { libc::sysconf(libc::_SC_PAGESIZE) };
    let page_size = if page_size > 0 { page_size as u64 } else { 16384 };
    let used_pages = (vm_raw[1] as u64) + (vm_raw[3] as u64) + (vm_raw[32] as u64);
    Some(used_pages.saturating_mul(page_size))
}

/// Parse macOS `KERN_PROCARGS2` buffer into a lowercased space-separated command line.
fn parse_procargs2(buf: &[u8]) -> String {
    if buf.len() < 4 {
        return String::new();
    }
    let argc = i32::from_ne_bytes([buf[0], buf[1], buf[2], buf[3]]).clamp(0, 64) as usize;
    let rest = &buf[4..];
    // exec_path\0 + zero padding + argv[0]\0 ... argv[argc-1]\0
    let mut out = String::new();
    // Skip/collect exec_path
    let exec_end = rest.iter().position(|&b| b == 0).unwrap_or(rest.len());
    if exec_end > 0 {
        out.push_str(&String::from_utf8_lossy(&rest[..exec_end]));
    }
    let mut i = exec_end;
    while i < rest.len() && rest[i] == 0 {
        i += 1;
    }
    for _ in 0..argc {
        if i >= rest.len() {
            break;
        }
        let rel_end = rest[i..].iter().position(|&b| b == 0).unwrap_or(rest.len() - i);
        if rel_end > 0 {
            if !out.is_empty() {
                out.push(' ');
            }
            out.push_str(&String::from_utf8_lossy(&rest[i..i + rel_end]));
        }
        i += rel_end + 1;
    }
    out.to_lowercase()
}

#[cfg(target_os = "macos")]
fn proc_args_lower(pid: i32, buf: &mut Vec<u8>) -> String {
    const KERN_PROCARGS2: libc::c_int = 49;
    const MAX_ARG_BUF: usize = 1024 * 1024;
    let mut mib: [libc::c_int; 3] = [libc::CTL_KERN, KERN_PROCARGS2, pid];
    if buf.len() < 32 * 1024 {
        buf.resize(32 * 1024, 0);
    }
    loop {
        let mut size = buf.len();
        let rc = unsafe {
            libc::sysctl(
                mib.as_mut_ptr(),
                mib.len() as libc::c_uint,
                buf.as_mut_ptr() as *mut libc::c_void,
                &mut size,
                std::ptr::null_mut(),
                0,
            )
        };
        if rc == 0 {
            if size < 4 {
                return String::new();
            }
            return parse_procargs2(&buf[..size]);
        }
        let errno = std::io::Error::last_os_error().raw_os_error();
        if errno == Some(libc::ENOMEM) && buf.len() < MAX_ARG_BUF {
            let new_len = (buf.len() * 2).min(MAX_ARG_BUF);
            buf.resize(new_len, 0);
            continue;
        }
        return String::new();
    }
}

#[cfg(target_os = "macos")]
fn proc_cpu_pct(pid: i32) -> f64 {
    // Verified macOS SDK constants/offsets for `libproc`:
    // PROC_PIDLISTTHREADS = 6, PROC_PIDTHREADINFO = 5,
    // sizeof(struct proc_threadinfo) = 112, pth_cpu_usage @ 16 (i32), TH_USAGE_SCALE = 1000.
    const PROC_PIDLISTTHREADS: i32 = 6;
    const PROC_PIDTHREADINFO: i32 = 5;
    const TH_USAGE_SCALE: f64 = 1000.0;
    const MAX_THREADS: usize = 4096;

    let mut tids = vec![0u64; 64];
    let count = loop {
        let nbytes = unsafe {
            proc_pidinfo(
                pid,
                PROC_PIDLISTTHREADS,
                0,
                tids.as_mut_ptr() as *mut libc::c_void,
                (tids.len() * std::mem::size_of::<u64>()) as i32,
            )
        };
        if nbytes <= 0 {
            return 0.0;
        }
        let n = (nbytes as usize) / std::mem::size_of::<u64>();
        if n >= tids.len() && tids.len() < MAX_THREADS {
            let next_len = (tids.len() * 2).min(MAX_THREADS);
            tids.resize(next_len, 0);
            continue;
        }
        break n.min(tids.len());
    };

    let mut total_usage: i64 = 0;
    let mut pti = [0u8; 112];
    for &tid in &tids[..count] {
        let r = unsafe {
            proc_pidinfo(
                pid,
                PROC_PIDTHREADINFO,
                tid,
                pti.as_mut_ptr() as *mut libc::c_void,
                pti.len() as i32,
            )
        };
        if r == pti.len() as i32 {
            let u = i32::from_ne_bytes([pti[16], pti[17], pti[18], pti[19]]);
            if u > 0 {
                total_usage += u as i64;
            }
        }
    }
    (total_usage as f64) * 100.0 / TH_USAGE_SCALE
}

const ACTIVE_TOOL_TARGETS: [(&str, &str); 9] = [
    ("pdflatex", "LaTeX"),
    ("xelatex", "XeLaTeX"),
    ("lualatex", "LuaLaTeX"),
    ("typst", "Typst"),
    ("tinymist", "Tinymist"),
    ("nvim", "Neovim"),
    ("flutter", "Flutter"),
    ("piano-studio", "Piano"),
    ("jupyter", "Jupyter"),
];

fn match_active_tools(haystack_low: &str, active_tools: &mut Vec<String>) {
    for (needle, label) in ACTIVE_TOOL_TARGETS {
        if haystack_low.contains(needle) && !active_tools.iter().any(|x| x == label) {
            active_tools.push(label.to_string());
        }
    }
}

/// Returns `(active_tools, midiserver_running)` in a single `KERN_PROC_ALL` scan.
#[cfg(target_os = "macos")]
fn scan_processes() -> (Vec<String>, bool) {
    // Verified macOS SDK offsets for `struct kinfo_proc`:
    // sizeof(kinfo_proc) = 648, kp_proc.p_pid @ 40 (i32), kp_proc.p_comm @ 243 ([c_char; 16]).
    const KINFO_PROC_SIZE: usize = 648;
    const PID_OFF: usize = 40;
    const COMM_OFF: usize = 243;
    const COMM_LEN: usize = 16;

    let mut mib: [libc::c_int; 3] = [libc::CTL_KERN, libc::KERN_PROC, libc::KERN_PROC_ALL];
    let mut len: usize = 0;
    if unsafe {
        libc::sysctl(
            mib.as_mut_ptr(),
            mib.len() as libc::c_uint,
            std::ptr::null_mut(),
            &mut len,
            std::ptr::null_mut(),
            0,
        )
    } != 0
        || len == 0
    {
        return (Vec::new(), false);
    }
    // Over-allocate slightly for new processes spawned between the two sysctl calls.
    len += KINFO_PROC_SIZE * 16;
    let mut buf = vec![0u8; len];
    if unsafe {
        libc::sysctl(
            mib.as_mut_ptr(),
            mib.len() as libc::c_uint,
            buf.as_mut_ptr() as *mut libc::c_void,
            &mut len,
            std::ptr::null_mut(),
            0,
        )
    } != 0
    {
        return (Vec::new(), false);
    }

    let nprocs = len / KINFO_PROC_SIZE;
    let mut active_tools: Vec<String> = Vec::new();
    let mut heavy_python = false;
    let mut midiserver_running = false;
    let mut arg_buf: Vec<u8> = Vec::new();

    for idx in 0..nprocs {
        let base = idx * KINFO_PROC_SIZE;
        let pid = i32::from_ne_bytes([
            buf[base + PID_OFF],
            buf[base + PID_OFF + 1],
            buf[base + PID_OFF + 2],
            buf[base + PID_OFF + 3],
        ]);
        if pid <= 0 {
            continue;
        }
        let comm_slice = &buf[base + COMM_OFF..base + COMM_OFF + COMM_LEN];
        let comm_end = comm_slice.iter().position(|&b| b == 0).unwrap_or(COMM_LEN);
        let comm_low = String::from_utf8_lossy(&comm_slice[..comm_end]).to_lowercase();
        if comm_low.is_empty() {
            continue;
        }
        if comm_low == "midiserver" {
            midiserver_running = true;
        }
        match_active_tools(&comm_low, &mut active_tools);

        let needs_args = comm_low.contains("python")
            || matches!(
                comm_low.as_str(),
                "dart"
                    | "node"
                    | "electron"
                    | "bun"
                    | "deno"
                    | "ruby"
                    | "cargo"
                    | "vite"
                    | "java"
                    | "uv"
            );
        if needs_args {
            let args_low = proc_args_lower(pid, &mut arg_buf);
            if !args_low.is_empty() {
                match_active_tools(&args_low, &mut active_tools);
            }
            if !heavy_python
                && (comm_low.contains("python") || args_low.contains("python"))
                && !args_low.contains("fetch_")
                && proc_cpu_pct(pid) >= 15.0
            {
                heavy_python = true;
            }
        }
    }

    if heavy_python && !active_tools.iter().any(|x| x == "Python CPU") {
        active_tools.insert(0, "Python CPU".to_string());
    }
    active_tools.truncate(5);
    (active_tools, midiserver_running)
}

#[cfg(not(target_os = "macos"))]
fn scan_processes() -> (Vec<String>, bool) {
    (Vec::new(), false)
}

fn avg_opt(vals: &[f64]) -> Option<f64> {
    if vals.is_empty() {
        None
    } else {
        Some(round1(vals.iter().sum::<f64>() / (vals.len() as f64)))
    }
}

fn summarize_thermal_readings(
    readings: &[(String, f64)],
) -> (Option<f64>, Option<f64>, Option<f64>) {
    let mut soc_primary = Vec::new();
    let mut soc_fallback = Vec::new();
    let mut gpu = Vec::new();
    let mut bat = Vec::new();

    for (name, temp) in readings {
        if !temp.is_finite() || !(15.0..=125.0).contains(temp) {
            continue;
        }
        let low = name.to_lowercase();
        if low.contains("pacc mtr")
            || low.contains("eacc mtr")
            || low.contains("soc mtr")
            || low.contains("pmgr soc die")
        {
            soc_primary.push(*temp);
        } else if low.contains("pmu tdie") || low.contains("pmu2 tdie") {
            soc_fallback.push(*temp);
        } else if low.contains("gpu mtr") {
            gpu.push(*temp);
        } else if low.contains("gas gauge battery") {
            bat.push(*temp);
        }
    }

    let cpu_temp = if !soc_primary.is_empty() {
        avg_opt(&soc_primary)
    } else {
        avg_opt(&soc_fallback)
    };
    (cpu_temp, avg_opt(&gpu), avg_opt(&bat))
}

#[cfg(target_os = "macos")]
fn read_apple_silicon_temps() -> (Option<f64>, Option<f64>, Option<f64>) {
    use std::ffi::c_void;
    use std::os::raw::c_char;

    #[link(name = "IOKit", kind = "framework")]
    extern "C" {
        fn IOHIDEventSystemClientCreate(allocator: *const c_void) -> *mut c_void;
        fn IOHIDEventSystemClientSetMatching(client: *mut c_void, match_dict: *const c_void);
        fn IOHIDEventSystemClientCopyServices(client: *mut c_void) -> *const c_void;
        fn IOHIDServiceClientCopyProperty(
            service: *const c_void,
            key: *const c_void,
        ) -> *const c_void;
        fn IOHIDServiceClientCopyEvent(
            service: *const c_void,
            event_type: i64,
            options: i32,
            timeout: i64,
        ) -> *const c_void;
        fn IOHIDEventGetFloatValue(event: *const c_void, field: i32) -> f64;
    }

    #[link(name = "CoreFoundation", kind = "framework")]
    extern "C" {
        static kCFTypeDictionaryKeyCallBacks: c_void;
        static kCFTypeDictionaryValueCallBacks: c_void;
        fn CFDictionaryCreate(
            alloc: *const c_void,
            keys: *const *const c_void,
            values: *const *const c_void,
            num_values: isize,
            key_callbacks: *const c_void,
            value_callbacks: *const c_void,
        ) -> *const c_void;
        fn CFNumberCreate(
            alloc: *const c_void,
            the_type: isize,
            value_ptr: *const c_void,
        ) -> *const c_void;
        fn CFArrayGetCount(the_array: *const c_void) -> isize;
        fn CFArrayGetValueAtIndex(the_array: *const c_void, idx: isize) -> *const c_void;
        fn CFStringGetCString(
            the_string: *const c_void,
            buffer: *mut c_char,
            buffer_size: isize,
            encoding: u32,
        ) -> u8;
    }

    const K_CF_STRING_ENCODING_UTF8: u32 = 0x0800_0100;
    const K_CF_NUMBER_SINT32_TYPE: isize = 3;
    const K_IOHID_EVENT_TYPE_TEMPERATURE: i64 = 15;
    const K_IOHID_TEMP_FIELD_LEVEL: i32 = 15 << 16;

    let Ok(k_page_c) = CString::new("PrimaryUsagePage") else {
        return (None, None, None);
    };
    let Ok(k_usage_c) = CString::new("PrimaryUsage") else {
        return (None, None, None);
    };
    let Ok(k_prod_c) = CString::new("Product") else {
        return (None, None, None);
    };

    let mut readings: Vec<(String, f64)> = Vec::new();
    // SAFETY: CoreFoundation and IOHID calls are checked for null pointers and every
    // Create/Copy return value is balanced with CFRelease.
    unsafe {
        let k_page = CFStringCreateWithCString(
            std::ptr::null(),
            k_page_c.as_ptr(),
            K_CF_STRING_ENCODING_UTF8,
        );
        let k_usage = CFStringCreateWithCString(
            std::ptr::null(),
            k_usage_c.as_ptr(),
            K_CF_STRING_ENCODING_UTF8,
        );
        let k_prod = CFStringCreateWithCString(
            std::ptr::null(),
            k_prod_c.as_ptr(),
            K_CF_STRING_ENCODING_UTF8,
        );
        let page_val: i32 = 0xff00;
        let usage_val: i32 = 5;
        let v_page = CFNumberCreate(
            std::ptr::null(),
            K_CF_NUMBER_SINT32_TYPE,
            (&page_val as *const i32).cast::<c_void>(),
        );
        let v_usage = CFNumberCreate(
            std::ptr::null(),
            K_CF_NUMBER_SINT32_TYPE,
            (&usage_val as *const i32).cast::<c_void>(),
        );

        let keys = [k_page, k_usage];
        let vals = [v_page, v_usage];
        let matching = if !k_page.is_null()
            && !k_usage.is_null()
            && !v_page.is_null()
            && !v_usage.is_null()
        {
            CFDictionaryCreate(
                std::ptr::null(),
                keys.as_ptr(),
                vals.as_ptr(),
                2,
                &kCFTypeDictionaryKeyCallBacks,
                &kCFTypeDictionaryValueCallBacks,
            )
        } else {
            std::ptr::null()
        };

        let client = if !matching.is_null() {
            IOHIDEventSystemClientCreate(std::ptr::null())
        } else {
            std::ptr::null_mut()
        };

        if !client.is_null() {
            IOHIDEventSystemClientSetMatching(client, matching);
            let services = IOHIDEventSystemClientCopyServices(client);
            if !services.is_null() {
                let count = CFArrayGetCount(services);
                let mut name_buf = [0_u8; 256];
                for i in 0..count {
                    let svc = CFArrayGetValueAtIndex(services, i);
                    if svc.is_null() {
                        continue;
                    }
                    let mut name = String::new();
                    if !k_prod.is_null() {
                        let name_cf = IOHIDServiceClientCopyProperty(svc, k_prod);
                        if !name_cf.is_null() {
                            if CFStringGetCString(
                                name_cf,
                                name_buf.as_mut_ptr().cast::<c_char>(),
                                name_buf.len() as isize,
                                K_CF_STRING_ENCODING_UTF8,
                            ) != 0
                            {
                                let nul = name_buf
                                    .iter()
                                    .position(|&b| b == 0)
                                    .unwrap_or(name_buf.len());
                                name = String::from_utf8_lossy(&name_buf[..nul]).into_owned();
                            }
                            CFRelease(name_cf);
                        }
                    }
                    let ev = IOHIDServiceClientCopyEvent(
                        svc,
                        K_IOHID_EVENT_TYPE_TEMPERATURE,
                        0,
                        0,
                    );
                    if !ev.is_null() {
                        let temp = IOHIDEventGetFloatValue(ev, K_IOHID_TEMP_FIELD_LEVEL);
                        readings.push((name, temp));
                        CFRelease(ev);
                    }
                }
                CFRelease(services);
            }
            CFRelease(client);
        }

        if !matching.is_null() {
            CFRelease(matching);
        }
        if !v_usage.is_null() {
            CFRelease(v_usage);
        }
        if !v_page.is_null() {
            CFRelease(v_page);
        }
        if !k_prod.is_null() {
            CFRelease(k_prod);
        }
        if !k_usage.is_null() {
            CFRelease(k_usage);
        }
        if !k_page.is_null() {
            CFRelease(k_page);
        }
    }

    summarize_thermal_readings(&readings)
}

#[cfg(not(target_os = "macos"))]
fn read_apple_silicon_temps() -> (Option<f64>, Option<f64>, Option<f64>) {
    (None, None, None)
}

fn get_compute_with_midi_hint() -> (ComputeInfo, bool) {
    let ncpu = std::thread::available_parallelism()
        .map(|n| n.get() as f64)
        .unwrap_or(8.0);
    let mut load = [0.0_f64; 3];
    let cpu_pct = if unsafe { libc::getloadavg(load.as_mut_ptr(), 3) } >= 1 {
        round1((load[0] / ncpu) * 100.0).min(100.0)
    } else {
        0.0
    };

    let gib = (1024.0_f64).powi(3);
    let mib = (1024.0_f64).powi(2);

    #[cfg(target_os = "macos")]
    let (mem_total_gb, mem_used_gb, swap_total_mb, swap_used_mb, uptime_str) = {
        let mem_total_gb = sysctl_struct::<u64>("hw.memsize")
            .map(|b| (b as f64) / gib)
            .unwrap_or(16.0);
        let mem_used_gb = get_vm_used_bytes()
            .map(|b| (b as f64) / gib)
            .unwrap_or(0.0);
        let (swap_total_mb, swap_used_mb) = sysctl_struct::<XswUsage>("vm.swapusage")
            .map(|x| ((x.xsu_total as f64) / mib, (x.xsu_used as f64) / mib))
            .unwrap_or((0.0, 0.0));
        let uptime_str = sysctl_struct::<libc::timeval>("kern.boottime")
            .map(|tv| format_uptime((now_unix_secs() as i64) - tv.tv_sec))
            .unwrap_or_else(|| "--".to_string());
        (mem_total_gb, mem_used_gb, swap_total_mb, swap_used_mb, uptime_str)
    };

    #[cfg(not(target_os = "macos"))]
    let (mem_total_gb, mem_used_gb, swap_total_mb, swap_used_mb, uptime_str) = {
        let _ = (gib, mib);
        (16.0, 0.0, 0.0, 0.0, "--".to_string())
    };

    let mem_pct = if mem_total_gb > 0.0 {
        (((mem_used_gb / mem_total_gb) * 100.0).round() as i64).min(100)
    } else {
        0
    };
    let swap_pct = if swap_total_mb > 0.0 {
        (((swap_used_mb / swap_total_mb) * 100.0).round() as i64).min(100)
    } else {
        0
    };

    let (active_tools, midiserver_running) = scan_processes();
    let (cpu_temp_c, gpu_temp_c, battery_temp_c) = read_apple_silicon_temps();
    let (cpu_history, mem_history) = update_metrics_history(cpu_pct, mem_pct);
    (
        ComputeInfo {
            cpu_pct,
            mem_used_gb: round1(mem_used_gb),
            mem_total_gb: round0(mem_total_gb),
            mem_pct,
            swap_used_mb: round0(swap_used_mb),
            swap_total_mb: round0(swap_total_mb),
            swap_pct,
            uptime: uptime_str,
            cpu_temp_c,
            gpu_temp_c,
            battery_temp_c,
            cpu_history,
            mem_history,
            active_tools,
        },
        midiserver_running,
    )
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HardwarePayload {
    pub serial: Vec<String>,
    pub midi: Vec<String>,
    pub network: NetworkInfo,
    pub net_speed: NetSpeed,
    pub disk: DiskInfo,
    pub compute: ComputeInfo,
}

pub fn fetch_hardware(force: bool) -> HardwarePayload {
    let net = get_network_ip();
    let net_speed = get_network_speed(&net.dev);
    let serial = get_serial_ports();
    let disk = get_disk();
    let (compute, midiserver_running) = get_compute_with_midi_hint();
    // Avoid waking an idle/stopped MIDIServer (which can stall 0.6s–5.6s on Mach IPC)
    // unless MIDIServer is already running or a USB MIDI Streaming interface is attached.
    let midi = if midiserver_running || has_usb_midi_interface() {
        cached_call("midi_devices", 15.0, force, || {
            Ok::<_, ()>(get_midi_devices())
        })
        .unwrap()
    } else {
        Vec::new()
    };
    HardwarePayload {
        serial,
        midi,
        network: net,
        net_speed,
        disk,
        compute,
    }
}

pub fn speedtest_start() -> bool {
    ensure_dirs();
    let st_file = cache_dir().join("speedtest.json");
    let now = now_unix_secs();
    let prev = fs::read_to_string(&st_file)
        .ok()
        .and_then(|s| serde_json::from_str::<Value>(&s).ok())
        .unwrap_or_else(|| json!({}));

    if prev.get("running").and_then(|v| v.as_bool()) == Some(true) {
        let started = prev
            .get("started_at")
            .and_then(|v| v.as_f64())
            .unwrap_or(0.0);
        if (now - started) < 45.0 {
            return false;
        }
    }

    let mut out = serde_json::Map::new();
    out.insert("running".into(), Value::Bool(true));
    out.insert("started_at".into(), json!(now));
    for k in ["dl_mbps", "ul_mbps", "rtt_ms", "updated_at"] {
        if let Some(v) = prev.get(k) {
            out.insert(k.into(), v.clone());
        }
    }
    let _ = fs::write(&st_file, Value::Object(out).to_string());
    true
}

pub fn speedtest_run() {
    ensure_dirs();
    let st_file = cache_dir().join("speedtest.json");
    let prev = fs::read_to_string(&st_file)
        .ok()
        .and_then(|s| serde_json::from_str::<Value>(&s).ok())
        .unwrap_or_else(|| json!({}));
    let now_hm = Local::now().format("%H:%M").to_string();

    let nq = resolve_bin("networkQuality", &["/usr/bin/networkQuality"]);
    let mut nq_cmd = Command::new(nq);
    nq_cmd.args(["-c", "-M", "8"]);
    let out = match run_command_timeout(&mut nq_cmd, Duration::from_secs(20)) {
        Ok(proc) if proc.status.success() && !proc.stdout.is_empty() => {
            match serde_json::from_slice::<Value>(&proc.stdout) {
                Ok(res) => {
                    let dl = res
                        .get("dl_throughput")
                        .and_then(|v| v.as_f64())
                        .unwrap_or(0.0)
                        / 1e6;
                    let ul = res
                        .get("ul_throughput")
                        .and_then(|v| v.as_f64())
                        .unwrap_or(0.0)
                        / 1e6;
                    let rtt = res
                        .get("base_rtt")
                        .and_then(|v| v.as_f64())
                        .unwrap_or(0.0)
                        .round() as i64;
                    json!({
                        "running": false,
                        "dl_mbps": round1(dl),
                        "ul_mbps": round1(ul),
                        "rtt_ms": rtt,
                        "updated_at": now_hm,
                        "error": "",
                    })
                }
                Err(e) => {
                    let mut m = prev.as_object().cloned().unwrap_or_default();
                    m.insert("running".into(), Value::Bool(false));
                    m.insert("error".into(), json!(e.to_string().chars().take(120).collect::<String>()));
                    m.insert("updated_at".into(), json!(now_hm));
                    Value::Object(m)
                }
            }
        }
        Ok(proc) => {
            let err = String::from_utf8_lossy(&proc.stderr).trim().to_string();
            let err = if err.is_empty() {
                "networkQuality failed".to_string()
            } else {
                err.chars().take(120).collect()
            };
            let mut m = prev.as_object().cloned().unwrap_or_default();
            m.insert("running".into(), Value::Bool(false));
            m.insert("error".into(), json!(err));
            m.insert("updated_at".into(), json!(now_hm));
            Value::Object(m)
        }
        Err(e) => {
            let mut m = prev.as_object().cloned().unwrap_or_default();
            m.insert("running".into(), Value::Bool(false));
            m.insert("error".into(), json!(e.to_string().chars().take(120).collect::<String>()));
            m.insert("updated_at".into(), json!(now_hm));
            Value::Object(m)
        }
    };
    let _ = fs::write(&st_file, out.to_string());
}

pub fn build_left_payload(cfg: &AppConfig, force_mod: &str) -> Value {
    let calendar = cached_call(
        "calendar",
        300.0,
        matches!(force_mod, "calendar" | "all"),
        || Ok::<_, ()>(fetch_calendar(cfg)),
    )
    .unwrap();
    let tasks = cached_call("tasks", 30.0, matches!(force_mod, "tasks" | "all"), || {
        Ok::<_, ()>(fetch_tasks(cfg))
    })
    .unwrap();
    let force_hw = matches!(force_mod, "hardware" | "all");
    let hardware = cached_call("hardware", 4.0, force_hw, || {
        Ok::<_, ()>(fetch_hardware(force_hw))
    })
    .unwrap();

    json!({
        "theme": sequoia_core::load_theme(),
        "clock": clock_json(),
        "pomodoro": get_pomodoro(),
        "calendar": calendar,
        "tasks": tasks,
        "hardware": hardware,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_ics_dt_and_day_label() {
        let (dt_all, all_day) = parse_ics_dt("20261226").unwrap();
        assert!(all_day);
        assert_eq!(format_naive_iso(dt_all), "2026-12-26T00:00:00");

        let (dt_loc, all_day_loc) = parse_ics_dt("20261226T093000").unwrap();
        assert!(!all_day_loc);
        assert_eq!(format_naive_iso(dt_loc), "2026-12-26T09:30:00");

        let (_dt_utc, all_day_utc) = parse_ics_dt("20261226T150000Z").unwrap();
        assert!(!all_day_utc);

        assert!(parse_ics_dt("").is_none());
        assert!(parse_ics_dt("invalid").is_none());

        let today = NaiveDate::from_ymd_opt(2026, 12, 26).unwrap();
        assert_eq!(day_label(today, today), "Hoy");
        assert_eq!(
            day_label(NaiveDate::from_ymd_opt(2026, 12, 27).unwrap(), today),
            "Mañana"
        );
        let mon = NaiveDate::from_ymd_opt(2026, 12, 28).unwrap();
        assert_eq!(day_label(mon, today), "Lun 28 dic");
    }

    #[test]
    fn test_is_ipv4_fmt_rate_and_uptime() {
        assert!(is_ipv4("192.168.100.99"));
        assert!(is_ipv4("0.0.0.0"));
        assert!(is_ipv4("255.255.255.255"));
        assert!(!is_ipv4("256.0.0.1"));
        assert!(!is_ipv4("192.168.1"));
        assert!(!is_ipv4("192.168.1.1.1"));
        assert!(!is_ipv4(""));
        assert!(!is_ipv4("a.b.c.d"));

        assert_eq!(fmt_rate(0.0), "0 B/s");
        assert_eq!(fmt_rate(512.0), "512 B/s");
        assert_eq!(fmt_rate(2048.0), "2.0 KB/s");
        assert_eq!(fmt_rate(50.0 * 1024.0), "50 KB/s");
        assert_eq!(fmt_rate(2.5 * 1024.0 * 1024.0), "2.5 MB/s");

        assert_eq!(format_uptime(-10), "0m");
        assert_eq!(format_uptime(0), "0m");
        assert_eq!(format_uptime(45 * 60), "45m");
        assert_eq!(format_uptime(3 * 3600 + 12 * 60), "3h 12m");
        assert_eq!(format_uptime(2 * 86400 + 5 * 3600), "2d 5h");
    }

    #[test]
    fn test_parse_procargs2_and_match_active_tools() {
        // Construct a synthetic KERN_PROCARGS2 buffer:
        // argc = 3, exec_path = "/usr/bin/Python3", padding zeros,
        // argv = ["python3", "-m", "jupyter", ...], followed by env var "NVIM_ENV=1" (must NOT be parsed)
        let mut buf = Vec::new();
        buf.extend_from_slice(&3i32.to_ne_bytes());
        buf.extend_from_slice(b"/usr/bin/Python3\0\0\0");
        buf.extend_from_slice(b"python3\0-m\0jupyter\0");
        buf.extend_from_slice(b"NVIM=should_not_leak\0");

        let parsed = parse_procargs2(&buf);
        assert!(parsed.contains("python3"));
        assert!(parsed.contains("jupyter"));
        assert!(!parsed.contains("should_not_leak"));
        assert_eq!(parse_procargs2(&[0, 1]), "");

        let mut tools = Vec::new();
        match_active_tools(&parsed, &mut tools);
        match_active_tools("nvim --headless", &mut tools);
        match_active_tools("nvim duplicate", &mut tools);
        assert_eq!(tools, vec!["Jupyter", "Neovim"]);
    }

    #[test]
    fn test_fetch_tasks_from_temp_notes() {
        let unique = format!(
            "sequoia-fetch-tasks-test-{}",
            std::time::SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        );
        let dir = std::env::temp_dir().join(unique);
        let daily = dir.join("daily");
        fs::create_dir_all(&daily).unwrap();
        let md = daily.join("2026-12-26.md");
        fs::write(
            &md,
            "# Notes\n- [ ] Task 1\n* [ ] Task 2\n- [x] Done 1\n- [X] Done 2\n- [ ] Task 3\n- [ ] Task 4\n- [ ] Task 5\n- [ ] Task 6\n",
        )
        .unwrap();

        let cfg = AppConfig {
            notes_dir: daily.to_string_lossy().into_owned(),
            notes_root: dir.to_string_lossy().into_owned(),
            ..AppConfig::default()
        };
        let payload = fetch_tasks(&cfg);
        assert_eq!(payload.open_total, 6);
        assert_eq!(payload.open.len(), 5);
        assert_eq!(payload.done_count, 2);
        assert_eq!(payload.open[0].text, "Task 1");
        assert_eq!(payload.open[0].file, "2026-12-26.md");

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_native_disk_and_compute_smoke() {
        let disk = get_disk();
        assert!(disk.total_gb > 0.0);
        assert!((0..=100).contains(&disk.pct));

        #[cfg(target_os = "macos")]
        {
            let mem = sysctl_struct::<u64>("hw.memsize").unwrap();
            assert!(mem > 0);
            let vm_used = get_vm_used_bytes().unwrap();
            assert!(vm_used > 0);
            // Smoke-check IOKit USB MIDI scan completes fast and safely
            let _ = has_usb_midi_interface();
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn test_proc_args_lower_handles_large_env() {
        // Spawn a real child with > 40 KiB of environment variables so KERN_PROCARGS2
        // must dynamically grow past the initial 32 KiB buffer without failing with ENOMEM.
        let mut child = Command::new("/bin/sleep")
            .arg("5")
            .env("SEQUOIA_LARGE_ENV_PAD", "X".repeat(40 * 1024))
            .spawn()
            .unwrap();
        let pid = child.id() as i32;
        let mut buf = Vec::new();
        let args_low = proc_args_lower(pid, &mut buf);
        let _ = child.kill();
        let _ = child.wait();
        assert!(
            args_low.contains("sleep") && args_low.contains("5"),
            "expected proc_args_lower to parse argv even with >40KiB env, got: {:?}",
            args_low
        );
    }

    #[test]
    fn test_summarize_thermal_readings_filters_outliers() {
        let readings = vec![
            ("pACC MTR Temp Sensor2".to_string(), 44.0),
            ("eACC MTR Temp Sensor3".to_string(), 40.0),
            ("SOC MTR Temp Sensor1".to_string(), 42.0),
            ("PMU tdev1".to_string(), -21.8),
            ("PMU tdie4".to_string(), 55.0),
            ("GPU MTR Temp Sensor1".to_string(), 38.0),
            ("GPU MTR Temp Sensor4".to_string(), 42.0),
            ("gas gauge battery".to_string(), 32.0),
            ("gas gauge battery".to_string(), 34.0),
            ("bogus hot".to_string(), 200.0),
        ];
        let (cpu, gpu, bat) = summarize_thermal_readings(&readings);
        assert_eq!(cpu, Some(42.0));
        assert_eq!(gpu, Some(40.0));
        assert_eq!(bat, Some(33.0));

        // Fallback to PMU tdie when no primary SoC/ACC sensors exist
        let fallback_only = vec![
            ("PMU tdie4".to_string(), 49.0),
            ("PMU2 tdie1".to_string(), 51.0),
            ("PMU tdev1".to_string(), -21.5),
        ];
        let (cpu_fb, gpu_fb, bat_fb) = summarize_thermal_readings(&fallback_only);
        assert_eq!(cpu_fb, Some(50.0));
        assert_eq!(gpu_fb, None);
        assert_eq!(bat_fb, None);
    }
}
