use crate::config::{home_dir, scripts_bin_dir, scripts_dir};
use std::io::{self, Read};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::thread;
use std::time::{Duration, Instant};

#[cfg(target_os = "macos")]
#[link(name = "CoreGraphics", kind = "framework")]
extern "C" {
    fn CGDisplayUsesForceToGray() -> bool;
}

#[cfg(target_os = "macos")]
#[link(name = "CoreFoundation", kind = "framework")]
extern "C" {
    fn CFStringGetLength(the_string: *const std::ffi::c_void) -> isize;
    fn CFStringGetMaximumSizeForEncoding(length: isize, encoding: u32) -> isize;
    fn CFStringGetCString(
        the_string: *const std::ffi::c_void,
        buffer: *mut std::os::raw::c_char,
        buffer_size: isize,
        encoding: u32,
    ) -> u8;
    fn CFRelease(cf: *const std::ffi::c_void);
}

/// Convert a retained `CFStringRef` into a Rust `String` and release it.
///
/// # Safety
/// `cf` must be either null or a valid, caller-owned `CFStringRef`.
#[cfg(target_os = "macos")]
pub unsafe fn cfstring_to_string_and_release(cf: *const std::ffi::c_void) -> Option<String> {
    const K_CF_STRING_ENCODING_UTF8: u32 = 0x0800_0100;
    if cf.is_null() {
        return None;
    }
    let len = CFStringGetLength(cf);
    let max_size = CFStringGetMaximumSizeForEncoding(len, K_CF_STRING_ENCODING_UTF8) + 1;
    let out = if max_size > 0 {
        let mut buf = vec![0u8; max_size as usize];
        let ok = CFStringGetCString(
            cf,
            buf.as_mut_ptr() as *mut std::os::raw::c_char,
            max_size,
            K_CF_STRING_ENCODING_UTF8,
        );
        if ok != 0 {
            let nul = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
            String::from_utf8(buf[..nul].to_vec()).ok()
        } else {
            None
        }
    } else {
        None
    };
    CFRelease(cf);
    out
}

#[cfg(target_os = "macos")]
pub fn get_reading_mode() -> bool {
    // SAFETY: Pure query into CoreGraphics display state with no pointer arguments.
    unsafe { CGDisplayUsesForceToGray() }
}

#[cfg(not(target_os = "macos"))]
pub fn get_reading_mode() -> bool {
    false
}

pub fn is_pid_alive(pid: i32) -> bool {
    if pid <= 0 {
        return false;
    }
    // SAFETY: kill(pid, 0) checks process existence without delivering a signal.
    unsafe { libc::kill(pid, 0) == 0 }
}

pub fn enriched_path() -> String {
    let home = home_dir();
    let extras = [
        "/opt/homebrew/bin".to_string(),
        "/opt/homebrew/sbin".to_string(),
        "/Library/TeX/texbin".to_string(),
        "/usr/local/bin".to_string(),
        home.join(".deno/bin").to_string_lossy().into_owned(),
        home.join(".local/bin").to_string_lossy().into_owned(),
        home.join(".cargo/bin").to_string_lossy().into_owned(),
        "/opt/miniconda3/bin".to_string(),
        scripts_bin_dir().to_string_lossy().into_owned(),
        scripts_dir().to_string_lossy().into_owned(),
        "/usr/bin".to_string(),
        "/bin".to_string(),
    ];
    let cur = std::env::var("PATH").unwrap_or_default();
    let mut merged: Vec<String> = Vec::new();
    for p in extras
        .into_iter()
        .chain(cur.split(':').map(|s| s.to_string()))
    {
        if !p.is_empty() && !merged.contains(&p) {
            merged.push(p);
        }
    }
    merged.join(":")
}

pub fn resolve_bin(name: &str, preferred: &[&str]) -> String {
    for cand in preferred {
        if Path::new(cand).is_file() {
            return (*cand).to_string();
        }
    }
    for dir in enriched_path().split(':') {
        let p = PathBuf::from(dir).join(name);
        if p.is_file() {
            return p.to_string_lossy().into_owned();
        }
    }
    name.to_string()
}

/// Run a command with a hard wall-clock timeout, capturing stdout & stderr without pipe deadlocks.
/// Runs the child in its own process group so timeouts cleanly terminate any descendant processes.
pub fn run_command_timeout(cmd: &mut Command, timeout: Duration) -> io::Result<Output> {
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    // SAFETY: setpgid(0, 0) is POSIX async-signal-safe and isolates the child process group.
    unsafe {
        cmd.pre_exec(|| {
            libc::setpgid(0, 0);
            Ok(())
        });
    }

    let mut child = cmd.spawn()?;
    let pid = child.id() as i32;
    let out_pipe = child.stdout.take();
    let err_pipe = child.stderr.take();

    let h_out = thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(mut p) = out_pipe {
            let _ = p.read_to_end(&mut buf);
        }
        buf
    });
    let h_err = thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(mut p) = err_pipe {
            let _ = p.read_to_end(&mut buf);
        }
        buf
    });

    let start = Instant::now();
    let mut sleep_ms = 1u64;
    let status = loop {
        match child.try_wait()? {
            Some(st) => break st,
            None => {
                let elapsed = start.elapsed();
                if elapsed >= timeout {
                    unsafe {
                        libc::kill(-pid, libc::SIGKILL);
                    }
                    let _ = child.kill();
                    let _ = child.wait();
                    let _ = h_out.join();
                    let _ = h_err.join();
                    return Err(io::Error::new(
                        io::ErrorKind::TimedOut,
                        format!("command timed out after {:?}", timeout),
                    ));
                }
                let rem = timeout - elapsed;
                thread::sleep(Duration::from_millis(sleep_ms).min(rem));
                sleep_ms = (sleep_ms * 2).min(15);
            }
        }
    };

    let stdout = h_out.join().unwrap_or_default();
    let stderr = h_err.join().unwrap_or_default();
    Ok(Output {
        status,
        stdout,
        stderr,
    })
}

pub fn notify_macos(title: &str, message: &str) {
    let safe_msg = message.replace('\\', "\\\\").replace('"', "'");
    let safe_title = title.replace('\\', "\\\\").replace('"', "'");
    let script = format!(
        "display notification \"{}\" with title \"{}\"",
        safe_msg, safe_title
    );
    let mut cmd = Command::new("osascript");
    cmd.args(["-e", &script]);
    let _ = run_command_timeout(&mut cmd, Duration::from_secs(2));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_run_command_timeout_ok_and_timeout() {
        let mut ok_cmd = Command::new("/bin/echo");
        ok_cmd.arg("hola");
        let out = run_command_timeout(&mut ok_cmd, Duration::from_secs(2)).unwrap();
        assert!(out.status.success());
        assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "hola");

        let mut slow_cmd = Command::new("/bin/sleep");
        slow_cmd.arg("5");
        let t0 = Instant::now();
        let err = run_command_timeout(&mut slow_cmd, Duration::from_millis(120)).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::TimedOut);
        assert!(t0.elapsed() < Duration::from_secs(2));
    }
}
