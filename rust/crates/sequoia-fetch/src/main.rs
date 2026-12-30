mod audio;
mod flashcards;
mod folders;
mod left;
mod right;
mod weather;
mod whatsapp;
mod workspace;

use chrono::{Local, NaiveDateTime};
use sequoia_core::cache::{cached_call, now_unix_secs};
use sequoia_core::config::{load_config, load_theme, AppConfig};
use sequoia_core::features::{
    is_caffeinate_running, load_features, save_features, set_caffeinate, set_feature_value,
    toggle_feature, FeatureFlags,
};
use sequoia_core::lock;
use sequoia_core::pomo;
use serde_json::{json, Value};
use std::env;
use std::process;
use std::thread;

fn parse_force_arg(args: &[String]) -> String {
    for i in 0..args.len() {
        if args[i] == "--force" {
            return args.get(i + 1).cloned().unwrap_or_else(|| "all".to_string());
        }
    }
    String::new()
}

fn synced_features() -> FeatureFlags {
    let mut f = load_features();
    f.idle_inhibit = is_caffeinate_running();
    f
}

fn clock_tools_json() -> Value {
    let mut tools = pomo::load_clock_tools();
    pomo::advance_clock_tools(&mut tools, now_unix_secs(), true);
    pomo::save_clock_tools(&tools);
    json!({
        "active_tab": tools.active_tab,
        "timer": {
            "duration": tools.timer.duration,
            "remaining": tools.timer.remaining.max(0),
            "remaining_fmt": pomo::fmt_mmss(tools.timer.remaining),
            "running": tools.timer.running,
            "finished": tools.timer.finished,
        },
        "stopwatch": {
            "elapsed": tools.stopwatch.elapsed.max(0),
            "elapsed_fmt": pomo::fmt_mmss(tools.stopwatch.elapsed),
            "running": tools.stopwatch.running,
            "laps": tools.stopwatch.laps.iter().map(|s| pomo::fmt_mmss(*s)).collect::<Vec<_>>(),
        }
    })
}

fn build_showcase_calendar() -> Value {
    let today = Local::now().format("%Y-%m-%d").to_string();
    json!({
        "events": [
            {
                "title": "Seminario de Geometría Diferencial",
                "start": format!("{}T11:30:00", today),
                "end": format!("{}T13:00:00", today),
                "day_label": "Hoy",
                "time_label": "11:30",
                "calendar": "Demo",
                "all_day": false
            },
            {
                "title": "Taller de Typst & LaTeX",
                "start": format!("{}T15:00:00", today),
                "end": format!("{}T16:30:00", today),
                "day_label": "Hoy",
                "time_label": "15:00",
                "calendar": "Demo",
                "all_day": false
            },
            {
                "title": "Revisión de notas FSRS",
                "start": format!("{}T19:00:00", today),
                "end": format!("{}T19:45:00", today),
                "day_label": "Hoy",
                "time_label": "19:00",
                "calendar": "Demo",
                "all_day": false
            }
        ],
        "total_events": 3,
        "source_label": "Showcase",
        "notion_configured": true,
        "updated_at": Local::now().format("%H:%M").to_string(),
    })
}

fn build_showcase_tasks() -> Value {
    json!({
        "open": [
            { "text": "Completar sesión de variedades suaves", "file": "demo.md" },
            { "text": "Revisar tarjetas FSRS pendientes", "file": "demo.md" },
            { "text": "Compilar apunte en Typst", "file": "demo.md" }
        ],
        "open_total": 3,
        "done_count": 4,
        "active_file": "demo.md"
    })
}

fn compute_upcoming_event_mins(cal: &Value) -> Option<(String, i64)> {
    let now = Local::now().naive_local();
    let events = cal.get("events")?.as_array()?;
    for ev in events {
        if ev.get("all_day").and_then(|v| v.as_bool()).unwrap_or(false) {
            continue;
        }
        let start_str = ev.get("start").and_then(|v| v.as_str()).unwrap_or("");
        let Ok(dt) = NaiveDateTime::parse_from_str(start_str, "%Y-%m-%dT%H:%M:%S") else {
            continue;
        };
        let mins = (dt - now).num_minutes();
        if (1..=10).contains(&mins) {
            let title = ev
                .get("title")
                .and_then(|v| v.as_str())
                .unwrap_or("Evento")
                .to_string();
            return Some((title, mins));
        }
    }
    None
}

fn build_island(
    features: &FeatureFlags,
    battery: &Value,
    calendar: &Value,
    pomo_widget: &left::PomodoroWidget,
    tools: &Value,
    now_playing: Option<&Value>,
) -> Value {
    if !features.dynamic_island || features.quiet_mode {
        return Value::Null;
    }

    let bat_present = battery.get("present").and_then(|v| v.as_bool()).unwrap_or(false);
    let bat_pct = battery.get("pct").and_then(|v| v.as_i64()).unwrap_or(100);
    let bat_chg = battery.get("charging").and_then(|v| v.as_bool()).unwrap_or(true);
    if bat_present && !bat_chg && bat_pct <= 20 {
        return json!({
            "id": format!("bat-{}", bat_pct / 5),
            "kind": "battery",
            "level": "warn",
            "title": format!("Batería baja: {}%", bat_pct),
            "meta": "Conecta el cargador",
            "action": "",
            "action_label": ""
        });
    }

    if let Some((title, mins)) = compute_upcoming_event_mins(calendar) {
        return json!({
            "id": format!("cal-{}-{}", title, mins),
            "kind": "calendar",
            "level": "info",
            "title": title,
            "meta": format!("en {} min", mins),
            "action": "open-notion-cal",
            "action_label": "Abrir"
        });
    }

    if tools
        .pointer("/timer/finished")
        .and_then(|v| v.as_bool())
        .unwrap_or(false)
    {
        return json!({
            "id": "timer-finished",
            "kind": "timer",
            "level": "live",
            "title": "Timer terminado",
            "meta": "00:00",
            "action": "timer-reset",
            "action_label": "OK"
        });
    }

    if pomo_widget.running && pomo_widget.state != "work" {
        let lbl = if pomo_widget.state == "long_break" {
            "Pausa larga"
        } else {
            "Descanso"
        };
        return json!({
            "id": format!("pomo-{}", pomo_widget.state),
            "kind": "timer",
            "level": "live",
            "title": lbl,
            "meta": pomo_widget.remaining_fmt,
            "action": "pomo-skip",
            "action_label": "Saltar"
        });
    }

    if pomo_widget.running && pomo_widget.state == "work" && pomo_widget.remaining <= 60 {
        return json!({
            "id": "pomo-ending",
            "kind": "timer",
            "level": "warn",
            "title": "Último minuto de enfoque",
            "meta": pomo_widget.remaining_fmt,
            "action": "pomo-toggle",
            "action_label": "Pausar"
        });
    }

    if let Some(np) = now_playing {
        let title = np.get("title").and_then(|v| v.as_str()).unwrap_or("Audio");
        let progress = np.get("progress").and_then(|v| v.as_f64()).unwrap_or(0.0);
        return json!({
            "id": format!("np-{}", title),
            "kind": "media",
            "level": "live",
            "title": title,
            "meta": "Sonando",
            "progress": progress,
            "action": "yt-toggle",
            "action_label": "Pausar"
        });
    }

    Value::Null
}

fn build_ambient_payload(cfg: &AppConfig, force: bool) -> Value {
    let features = synced_features();
    let weather_val = if features.weather_widget || features.solar_clock {
        weather::fetch_weather(cfg, force)
    } else {
        weather::WeatherPayload::default()
    };
    let solar = weather::solar_context(&weather_val);
    let pomo_st = pomo::load_state();
    let freeze_animations = features.focus_unified && (features.focus_active || pomo_st.running);

    json!({
        "theme": load_theme(),
        "features": features,
        "solar": solar,
        "weather": {
            "ok": weather_val.ok,
            "city": weather_val.city,
            "temp_c": weather_val.temp_c,
            "condition": weather_val.condition,
            "weather_code": weather_val.weather_code,
            "is_day": weather_val.is_day,
            "is_rain": weather_val.is_rain,
        },
        "focus_active": features.focus_active || pomo_st.running,
        "freeze_animations": freeze_animations,
    })
}

fn apply_focus_mode(target: Option<bool>) -> Value {
    let mut features = load_features();
    let next_on = target.unwrap_or(!features.focus_active);
    features.focus_active = next_on;

    let mut pomo_st = pomo::load_state();
    if next_on {
        if !pomo_st.running {
            pomo_st.state = "work".to_string();
            if pomo_st.remaining <= 0 {
                pomo_st.remaining = pomo_st.work;
            }
            pomo_st.running = true;
            pomo_st.last_tick = Some(now_unix_secs());
            pomo::save_state(&pomo_st);
        }
        let mut lcfg = lock::load_lock_config();
        lcfg.manual_lock = true;
        lock::save_lock_config(&lcfg);
        pomo::spawn_social_lock_sync();
        features.idle_inhibit = set_caffeinate(true);
    } else {
        if pomo_st.running {
            pomo::advance(&mut pomo_st, false);
            pomo_st.running = false;
            pomo_st.last_tick = None;
            pomo::save_state(&pomo_st);
        }
        let mut lcfg = lock::load_lock_config();
        lcfg.manual_lock = false;
        lock::save_lock_config(&lcfg);
        pomo::spawn_social_lock_sync();
        features.idle_inhibit = set_caffeinate(false);
    }

    save_features(&features);
    json!({ "ok": true, "focus_active": next_on, "features": features })
}

fn build_dock_payload(cfg: &AppConfig, force_mod: &str) -> Value {
    let features = synced_features();
    let force_weather = matches!(force_mod, "weather" | "all");

    // Run independent cached modules concurrently so cold-cache refreshes stay ultra fast.
    let (
        geometry,
        gh,
        repos,
        calendar,
        tasks,
        kandly,
        hardware,
        audio_val,
        weather_val,
        workspaces,
        battery,
        privacy,
        now_playing,
    ) = thread::scope(|s| {
        let h_geom = s.spawn(|| {
            cached_call(
                "geometry",
                120.0,
                matches!(force_mod, "geometry" | "all"),
                || Ok::<_, ()>(right::fetch_geometry(cfg)),
            )
            .unwrap()
        });
        let h_gh = s.spawn(|| {
            cached_call(
                "github",
                1800.0,
                matches!(force_mod, "github" | "all"),
                || right::fetch_github_contributions(cfg),
            )
            .unwrap_or_else(|_| right::default_github(cfg))
        });
        let h_repos = s.spawn(|| {
            cached_call(
                "local_repos",
                60.0,
                matches!(force_mod, "github" | "repos" | "all"),
                || Ok::<_, ()>(right::fetch_local_repos(cfg)),
            )
            .unwrap()
        });
        let h_cal = s.spawn(|| {
            cached_call(
                "calendar",
                300.0,
                matches!(force_mod, "calendar" | "all"),
                || Ok::<_, ()>(left::fetch_calendar(cfg)),
            )
            .unwrap()
        });
        let h_tasks = s.spawn(|| {
            cached_call("tasks", 30.0, matches!(force_mod, "tasks" | "all"), || {
                Ok::<_, ()>(left::fetch_tasks(cfg))
            })
            .unwrap()
        });
        let h_kandly = s.spawn(|| {
            cached_call(
                "kandly",
                15.0,
                matches!(force_mod, "kandly" | "all"),
                || Ok::<_, ()>(flashcards::fetch_kandly_summary()),
            )
            .unwrap()
        });
        let h_hw = s.spawn(|| {
            let force_hw = matches!(force_mod, "hardware" | "all");
            cached_call("hardware", 4.0, force_hw, || {
                Ok::<_, ()>(left::fetch_hardware(force_hw))
            })
            .unwrap()
        });
        let h_audio = s.spawn(|| {
            let force_bt = matches!(force_mod, "audio" | "bt_devices" | "all");
            cached_call("audio", 5.0, force_bt, || {
                Ok::<_, ()>(audio::fetch_audio(force_bt))
            })
            .unwrap()
        });
        let h_weather = s.spawn(|| {
            if features.weather_widget || features.solar_clock {
                weather::fetch_weather(cfg, force_weather)
            } else {
                weather::WeatherPayload::default()
            }
        });
        let h_ws = s.spawn(|| {
            if features.workspaces_pill {
                workspace::fetch_workspaces()
            } else {
                json!({ "available": false, "focused": "1", "occupied": [] })
            }
        });
        let h_bat = s.spawn(workspace::fetch_battery);
        let h_priv = s.spawn(workspace::fetch_privacy);
        let h_np = s.spawn(|| {
            if features.dynamic_island && !features.quiet_mode {
                workspace::probe_yt_now_playing()
            } else {
                None
            }
        });

        (
            h_geom.join().unwrap(),
            h_gh.join().unwrap(),
            h_repos.join().unwrap(),
            h_cal.join().unwrap(),
            h_tasks.join().unwrap(),
            h_kandly.join().unwrap(),
            h_hw.join().unwrap(),
            h_audio.join().unwrap(),
            h_weather.join().unwrap(),
            h_ws.join().unwrap(),
            h_bat.join().unwrap(),
            h_priv.join().unwrap(),
            h_np.join().unwrap(),
        )
    });

    let pomo_widget = left::get_pomodoro();
    let tools = clock_tools_json();
    let appearance = workspace::fetch_appearance_catalog();

    let mut cal_val = serde_json::to_value(&calendar).unwrap_or_else(|_| json!({}));
    let mut tasks_val = serde_json::to_value(&tasks).unwrap_or_else(|_| json!({}));
    let mut hw_val = serde_json::to_value(&hardware).unwrap_or_else(|_| json!({}));

    if features.showcase_mode {
        cal_val = build_showcase_calendar();
        tasks_val = build_showcase_tasks();
        if let Some(ip_slot) = hw_val.pointer_mut("/network/ip") {
            *ip_slot = json!("192.168.•••.•••");
        }
    }

    let island = build_island(
        &features,
        &battery,
        &cal_val,
        &pomo_widget,
        &tools,
        now_playing.as_ref(),
    );

    json!({
        "theme": load_theme(),
        "clock": left::clock_json(),
        "pomodoro": pomo_widget,
        "clock_tools": tools,
        "calendar": cal_val,
        "tasks": tasks_val,
        "geometry": geometry,
        "kandly": kandly,
        "github": gh,
        "repos": repos,
        "hardware": hw_val,
        "audio": audio_val,
        "features": features,
        "weather": weather_val,
        "solar": weather::solar_context(&weather_val),
        "workspaces": workspaces,
        "battery": battery,
        "privacy": privacy,
        "appearance": appearance,
        "island": island,
    })
}

fn main() {
    let args: Vec<String> = env::args().collect();
    let sub = args.get(1).map(|s| s.as_str()).unwrap_or("dock");
    let rest = if args.len() > 2 { &args[2..] } else { &[] };

    match sub {
        "dock" => {
            let cfg = load_config();
            let force_mod = parse_force_arg(rest);
            let out = build_dock_payload(&cfg, &force_mod);
            println!("{}", out);
        }
        "ambient" => {
            let cfg = load_config();
            let force = rest.iter().any(|a| a == "--force");
            println!("{}", build_ambient_payload(&cfg, force));
        }
        "feature-toggle" => {
            let key = rest.first().map(|s| s.as_str()).unwrap_or("");
            match toggle_feature(key) {
                Ok(flags) => println!("{}", serde_json::to_string(&flags).unwrap()),
                Err(e) => {
                    eprintln!("{}", e);
                    process::exit(1);
                }
            }
        }
        "feature-set" => {
            let key = rest.first().map(|s| s.as_str()).unwrap_or("");
            let val = rest.get(1).map(|s| s.as_str()).unwrap_or("");
            match set_feature_value(key, val) {
                Ok(flags) => println!("{}", serde_json::to_string(&flags).unwrap()),
                Err(e) => {
                    eprintln!("{}", e);
                    process::exit(1);
                }
            }
        }
        "focus-toggle" => {
            println!("{}", apply_focus_mode(None));
        }
        "focus-on" => {
            println!("{}", apply_focus_mode(Some(true)));
        }
        "focus-off" => {
            println!("{}", apply_focus_mode(Some(false)));
        }
        "idle-toggle" => match toggle_feature("idle_inhibit") {
            Ok(flags) => println!("{}", serde_json::to_string(&flags).unwrap()),
            Err(e) => {
                eprintln!("{}", e);
                process::exit(1);
            }
        },
        "left" => {
            let cfg = load_config();
            let force_mod = parse_force_arg(rest);
            let out = left::build_left_payload(&cfg, &force_mod);
            println!("{}", out);
        }
        "right" => {
            let cfg = load_config();
            let force_mod = parse_force_arg(rest);
            let out = right::build_right_payload(&cfg, &force_mod);
            println!("{}", out);
        }
        "audio" => {
            let force = rest.iter().any(|a| a == "--force");
            let out = audio::fetch_audio(force);
            println!("{}", out);
        }
        "folders" => {
            let cfg = load_config();
            let force = rest.iter().any(|a| a == "--force");
            let out = folders::build_folders_payload(&cfg, force);
            println!("{}", out);
        }
        "flashcards" => {
            let force = rest.iter().any(|a| a == "--force");
            let out = flashcards::build_flashcards_payload(force);
            println!("{}", out);
        }
        "whatsapp" => {
            whatsapp::run_cli(rest);
        }
        // ── Fast helper commands used by actions.sh ──────────────────────
        "theme-colors" => {
            let t = load_theme();
            println!(
                "{}",
                t.get("background").map(|s| s.as_str()).unwrap_or("#edeef2")
            );
            println!(
                "{}",
                t.get("foreground").map(|s| s.as_str()).unwrap_or("#282930")
            );
        }
        "speedtest-start" => {
            println!("{}", if left::speedtest_start() { "1" } else { "0" });
        }
        "speedtest-run" => {
            left::speedtest_run();
        }
        "audio-set-target" => {
            let name = rest.first().map(|s| s.as_str()).unwrap_or("");
            let only_if_exists = rest.iter().any(|a| a == "--if-exists");
            if !name.is_empty() {
                audio::action_set_target_output(name, only_if_exists);
            }
        }
        "audio-toggle-mic" => {
            audio::action_toggle_mic();
        }
        "audio-eq-preset" => {
            let preset = rest.first().map(|s| s.as_str()).unwrap_or("Standard");
            audio::action_eq_preset(preset);
        }
        "audio-eq-bands" => {
            let preset = rest.first().map(|s| s.as_str()).unwrap_or("Custom 1");
            let csv = rest.get(1).map(|s| s.as_str()).unwrap_or("");
            if !csv.is_empty() {
                audio::action_eq_bands(preset, csv);
            }
        }
        "audio-eq-toggle" => {
            println!("{}", audio::action_eq_toggle());
        }
        "-h" | "--help" => {
            println!(
                "Usage: sequoia-fetch <dock|ambient|left|right|audio|folders|flashcards|whatsapp|feature-toggle|feature-set|focus-toggle|idle-toggle> [--force <mod>]"
            );
        }
        _ => {
            eprintln!("Unknown subcommand: {}", sub);
            process::exit(1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(args: &[&str]) -> Vec<String> {
        args.iter().map(|a| (*a).to_string()).collect()
    }

    #[test]
    fn test_parse_force_arg() {
        assert_eq!(parse_force_arg(&s(&[])), "");
        assert_eq!(parse_force_arg(&s(&["foo", "bar"])), "");
        assert_eq!(parse_force_arg(&s(&["--force"])), "all");
        assert_eq!(parse_force_arg(&s(&["--force", "hardware"])), "hardware");
        assert_eq!(
            parse_force_arg(&s(&["extra", "--force", "audio"])),
            "audio"
        );
    }
}
