use sequoia_core::config::cache_dir;
use sequoia_core::lock::{
    compute_status, enforce_chrome_once, load_lock_config, lock_pid_file, read_watcher_pid,
    save_lock_config, sync, SocialLockConfig, SocialLockStatus,
};
use sequoia_core::macos::notify_macos;
use std::env;
use std::fs;
use std::process;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::Duration;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LockCmd {
    Status,
    Sync,
    Toggle,
    ToggleLink,
    Watch,
}

fn parse_cmd(args: &[String]) -> Result<LockCmd, String> {
    let raw = args.get(1).map(|s| s.as_str()).unwrap_or("status");
    match raw {
        "status" => Ok(LockCmd::Status),
        "sync" => Ok(LockCmd::Sync),
        "toggle" => Ok(LockCmd::Toggle),
        "toggle-link" => Ok(LockCmd::ToggleLink),
        "watch" => Ok(LockCmd::Watch),
        _ => {
            let prog = args
                .first()
                .map(|s| s.as_str())
                .unwrap_or("sequoia-lock");
            Err(format!(
                "Usage: {} [status|sync|toggle|toggle-link|watch]",
                prog
            ))
        }
    }
}

fn apply_config_toggle(cmd: LockCmd, cfg: &mut SocialLockConfig) {
    match cmd {
        LockCmd::Toggle => cfg.manual_lock = !cfg.manual_lock,
        LockCmd::ToggleLink => cfg.link_pomodoro = !cfg.link_pomodoro,
        _ => {}
    }
}

fn toggle_notification_message(st: &SocialLockStatus) -> (&'static str, &'static str) {
    if st.manual_lock {
        ("Modo Lock", "Modo Lock activado (Chrome)")
    } else if st.pomo_active {
        (
            "Modo Lock",
            "Lock manual desactivado (sigue activo por Pomodoro)",
        )
    } else {
        ("Modo Lock", "Modo Lock desactivado")
    }
}

fn watch() {
    let _ = fs::create_dir_all(cache_dir());
    let my_pid = process::id() as i32;
    if let Some(existing) = read_watcher_pid() {
        if existing != my_pid {
            return;
        }
    }

    let pid_file = lock_pid_file();
    let _ = fs::write(&pid_file, my_pid.to_string());

    let stop = Arc::new(AtomicBool::new(false));
    let _ = signal_hook::flag::register(signal_hook::consts::SIGTERM, Arc::clone(&stop));
    let _ = signal_hook::flag::register(signal_hook::consts::SIGINT, Arc::clone(&stop));

    while !stop.load(Ordering::Relaxed) {
        let st = compute_status();
        if !st.active {
            break;
        }
        enforce_chrome_once(&st.domains);
        for _ in 0..15 {
            if stop.load(Ordering::Relaxed) {
                break;
            }
            thread::sleep(Duration::from_millis(100));
        }
    }

    if let Ok(raw) = fs::read_to_string(&pid_file) {
        if raw.trim() == my_pid.to_string() {
            let _ = fs::remove_file(&pid_file);
        }
    }
}

fn main() {
    let args: Vec<String> = env::args().collect();
    let cmd = match parse_cmd(&args) {
        Ok(c) => c,
        Err(usage) => {
            eprintln!("{}", usage);
            process::exit(1);
        }
    };

    match cmd {
        LockCmd::Status => {
            let st = compute_status();
            println!(
                "{}",
                serde_json::to_string(&st).unwrap_or_else(|_| "{}".into())
            );
        }
        LockCmd::Sync => {
            let st = sync();
            println!(
                "{}",
                serde_json::to_string(&st).unwrap_or_else(|_| "{}".into())
            );
        }
        LockCmd::Toggle => {
            let mut cfg = load_lock_config();
            apply_config_toggle(LockCmd::Toggle, &mut cfg);
            save_lock_config(&cfg);
            let st = sync();
            let (title, msg) = toggle_notification_message(&st);
            notify_macos(title, msg);
            println!(
                "{}",
                serde_json::to_string(&st).unwrap_or_else(|_| "{}".into())
            );
        }
        LockCmd::ToggleLink => {
            let mut cfg = load_lock_config();
            apply_config_toggle(LockCmd::ToggleLink, &mut cfg);
            save_lock_config(&cfg);
            let st = sync();
            println!(
                "{}",
                serde_json::to_string(&st).unwrap_or_else(|_| "{}".into())
            );
        }
        LockCmd::Watch => {
            watch();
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
    fn test_parse_cmd_all_variants() {
        assert_eq!(parse_cmd(&s(&["sequoia-lock"])).unwrap(), LockCmd::Status);
        assert_eq!(
            parse_cmd(&s(&["sequoia-lock", "status"])).unwrap(),
            LockCmd::Status
        );
        assert_eq!(
            parse_cmd(&s(&["sequoia-lock", "sync"])).unwrap(),
            LockCmd::Sync
        );
        assert_eq!(
            parse_cmd(&s(&["sequoia-lock", "toggle"])).unwrap(),
            LockCmd::Toggle
        );
        assert_eq!(
            parse_cmd(&s(&["sequoia-lock", "toggle-link"])).unwrap(),
            LockCmd::ToggleLink
        );
        assert_eq!(
            parse_cmd(&s(&["sequoia-lock", "watch"])).unwrap(),
            LockCmd::Watch
        );
        let err = parse_cmd(&s(&["sequoia-lock", "unknown"])).unwrap_err();
        assert!(err.contains("Usage:"));
    }

    #[test]
    fn test_apply_config_toggle_and_notifications() {
        let mut cfg = SocialLockConfig::default();
        let orig_link = cfg.link_pomodoro;
        let orig_manual = cfg.manual_lock;

        apply_config_toggle(LockCmd::Toggle, &mut cfg);
        assert_eq!(cfg.manual_lock, !orig_manual);
        assert_eq!(cfg.link_pomodoro, orig_link);

        apply_config_toggle(LockCmd::ToggleLink, &mut cfg);
        assert_eq!(cfg.link_pomodoro, !orig_link);

        let st_on = SocialLockStatus {
            active: true,
            manual_lock: true,
            link_pomodoro: true,
            pomo_active: false,
            reason: "manual".into(),
            domains: vec!["youtube.com".into()],
            blocked_today: 0,
            watcher_running: true,
        };
        assert_eq!(
            toggle_notification_message(&st_on),
            ("Modo Lock", "Modo Lock activado (Chrome)")
        );

        let st_pomo = SocialLockStatus {
            manual_lock: false,
            pomo_active: true,
            ..st_on.clone()
        };
        assert!(toggle_notification_message(&st_pomo).1.contains("Pomodoro"));

        let st_off = SocialLockStatus {
            active: false,
            manual_lock: false,
            pomo_active: false,
            ..st_on
        };
        assert_eq!(
            toggle_notification_message(&st_off),
            ("Modo Lock", "Modo Lock desactivado")
        );

        let json_str = serde_json::to_string(&st_off).unwrap();
        let val: serde_json::Value = serde_json::from_str(&json_str).unwrap();
        assert_eq!(val["active"], false);
        assert_eq!(val["domains"][0], "youtube.com");
    }
}
