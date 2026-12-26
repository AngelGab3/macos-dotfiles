use sequoia_core::cache::now_unix_secs;
use sequoia_core::pomo::{
    advance, format_output, load_state, next_phase, save_state, spawn_social_lock_sync,
    PomodoroState,
};
use std::env;
use std::process;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PomoCmd {
    Status,
    Toggle,
    Reset,
    Skip,
}

fn parse_cmd(args: &[String]) -> Result<PomoCmd, String> {
    let raw = args.get(1).map(|s| s.as_str()).unwrap_or("status");
    match raw {
        "status" => Ok(PomoCmd::Status),
        "toggle" => Ok(PomoCmd::Toggle),
        "reset" => Ok(PomoCmd::Reset),
        "skip" => Ok(PomoCmd::Skip),
        _ => {
            let prog = args
                .first()
                .map(|s| s.as_str())
                .unwrap_or("sequoia-pomo");
            Err(format!("Usage: {} [status|toggle|reset|skip]", prog))
        }
    }
}

/// Apply a CLI command to `data`, returning whether social-lock should be synced.
fn apply_cmd(cmd: PomoCmd, data: &mut PomodoroState, now: f64, notify: bool) -> bool {
    match cmd {
        PomoCmd::Status => {
            let prev_state = data.state.clone();
            advance(data, notify);
            data.state != prev_state
        }
        PomoCmd::Toggle => {
            advance(data, notify);
            data.running = !data.running;
            data.last_tick = if data.running { Some(now) } else { None };
            true
        }
        PomoCmd::Reset => {
            *data = PomodoroState::default();
            true
        }
        PomoCmd::Skip => {
            next_phase(data, notify);
            data.last_tick = if data.running { Some(now) } else { None };
            true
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
    let mut data = load_state();
    let should_sync = apply_cmd(cmd, &mut data, now_unix_secs(), true);
    save_state(&data);
    if should_sync {
        spawn_social_lock_sync();
    }
    println!("{}", format_output(&data));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(args: &[&str]) -> Vec<String> {
        args.iter().map(|a| (*a).to_string()).collect()
    }

    #[test]
    fn test_parse_cmd_valid_and_invalid() {
        assert_eq!(parse_cmd(&s(&["sequoia-pomo"])).unwrap(), PomoCmd::Status);
        assert_eq!(
            parse_cmd(&s(&["sequoia-pomo", "status"])).unwrap(),
            PomoCmd::Status
        );
        assert_eq!(
            parse_cmd(&s(&["sequoia-pomo", "toggle"])).unwrap(),
            PomoCmd::Toggle
        );
        assert_eq!(
            parse_cmd(&s(&["sequoia-pomo", "reset"])).unwrap(),
            PomoCmd::Reset
        );
        assert_eq!(
            parse_cmd(&s(&["sequoia-pomo", "skip"])).unwrap(),
            PomoCmd::Skip
        );
        let err = parse_cmd(&s(&["sequoia-pomo", "nope"])).unwrap_err();
        assert!(err.contains("Usage:"));
    }

    #[test]
    fn test_apply_cmd_toggle_skip_reset_and_format() {
        let mut st = PomodoroState::default();
        assert!(!st.running);
        assert_eq!(st.state, "work");

        // Status while paused does not trigger sync
        assert!(!apply_cmd(PomoCmd::Status, &mut st, 1000.0, false));
        assert!(!st.running);

        // Toggle starts the timer
        assert!(apply_cmd(PomoCmd::Toggle, &mut st, 1000.0, false));
        assert!(st.running);
        assert_eq!(st.last_tick, Some(1000.0));

        // Skip transitions from work -> short_break and keeps running timestamp updated
        assert!(apply_cmd(PomoCmd::Skip, &mut st, 1050.0, false));
        assert_eq!(st.state, "short_break");
        assert_eq!(st.cycles, 1);
        assert_eq!(st.last_tick, Some(1050.0));

        // Toggle pauses and clears last_tick
        assert!(apply_cmd(PomoCmd::Toggle, &mut st, 1060.0, false));
        assert!(!st.running);
        assert_eq!(st.last_tick, None);

        // Reset restores defaults
        assert!(apply_cmd(PomoCmd::Reset, &mut st, 1100.0, false));
        assert_eq!(st.state, "work");
        assert_eq!(st.cycles, 0);
        assert!(!st.running);

        let formatted = format_output(&st);
        assert!(formatted.contains("25:00"));
    }
}
