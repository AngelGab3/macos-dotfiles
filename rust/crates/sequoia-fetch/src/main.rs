mod audio;
mod flashcards;
mod folders;
mod left;
mod right;
mod whatsapp;

use sequoia_core::cache::cached_call;
use sequoia_core::config::{load_config, load_theme, AppConfig};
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

fn build_dock_payload(cfg: &AppConfig, force_mod: &str) -> Value {
    // Run independent cached modules concurrently so cold-cache refreshes stay ultra fast.
    let (geometry, gh, repos, calendar, tasks, kandly, hardware, audio_val) = thread::scope(|s| {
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

        (
            h_geom.join().unwrap(),
            h_gh.join().unwrap(),
            h_repos.join().unwrap(),
            h_cal.join().unwrap(),
            h_tasks.join().unwrap(),
            h_kandly.join().unwrap(),
            h_hw.join().unwrap(),
            h_audio.join().unwrap(),
        )
    });

    json!({
        "theme": load_theme(),
        "clock": left::clock_json(),
        "pomodoro": left::get_pomodoro(),
        "calendar": calendar,
        "tasks": tasks,
        "geometry": geometry,
        "kandly": kandly,
        "github": gh,
        "repos": repos,
        "hardware": hardware,
        "audio": audio_val,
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
                "Usage: sequoia-fetch <dock|left|right|audio|folders|flashcards|whatsapp> [--force <mod>]"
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
