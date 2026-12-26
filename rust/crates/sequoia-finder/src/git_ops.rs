use crate::theme::{ACCENT_AHEAD, ACCENT_CLEAN, ACCENT_DIRTY, FG_MUTED};
use sequoia_core::config::home_dir;
use sequoia_core::macos::run_command_timeout;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

#[derive(Debug, Clone)]
pub struct GitInfo {
    pub is_repo: bool,
    pub root: PathBuf,
    pub branch: String,
    pub dirty: usize,
    #[allow(dead_code)]
    pub staged: usize,
    #[allow(dead_code)]
    pub untracked: usize,
    pub ahead: usize,
    pub behind: usize,
    pub remote: String,
    pub short_status: Vec<String>,
    pub recent_commits: Vec<String>,
    pub fetched_at: Instant,
}

impl GitInfo {
    pub fn badge_text(&self) -> String {
        let mut br = self.branch.clone();
        if br.chars().count() > 10 {
            br = format!("{}…", br.chars().take(9).collect::<String>());
        }
        let mut parts = vec![br];
        if self.dirty > 0 {
            parts.push(format!("●{}", self.dirty));
        } else {
            parts.push("✓".to_string());
        }
        if self.ahead > 0 {
            parts.push(format!("↑{}", self.ahead));
        }
        if self.behind > 0 {
            parts.push(format!("↓{}", self.behind));
        }
        parts.join(" ")
    }

    pub fn badge_color(&self) -> &'static str {
        if self.dirty > 0 {
            ACCENT_DIRTY
        } else if self.ahead > 0 || self.behind > 0 {
            ACCENT_AHEAD
        } else if self.is_repo {
            ACCENT_CLEAN
        } else {
            FG_MUTED
        }
    }
}

fn git_cmd(repo_path: &Path) -> Command {
    let mut cmd = Command::new("git");
    cmd.arg("-C")
        .arg(repo_path)
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("LC_ALL", "C");
    cmd
}

/// Parse a single `git status --porcelain=v2` changed/unmerged/untracked line
/// preserving spaces in filenames and both sides of rename/copy entries.
fn parse_porcelain_v2_entry(line: &str) -> Option<(bool, bool, String)> {
    if line.starts_with("1 ") {
        // 1 <XY> <sub> <mH> <mI> <mW> <hH> <hI> <path>
        let mut it = line.splitn(9, ' ');
        let _tag = it.next()?;
        let xy = it.next()?;
        let path = it.nth(6)?;
        let staged = xy.as_bytes().first().map(|&b| b != b'.').unwrap_or(false);
        return Some((staged, false, format!("{} {}", xy.replace('.', " "), path)));
    }
    if line.starts_with("2 ") {
        // 2 <XY> <sub> <mH> <mI> <mW> <hH> <hI> <X><score> <path>\t<origPath>
        let mut it = line.splitn(10, ' ');
        let _tag = it.next()?;
        let xy = it.next()?;
        let rest = it.nth(7)?;
        let staged = xy.as_bytes().first().map(|&b| b != b'.').unwrap_or(false);
        let display = if let Some((new_path, orig_path)) = rest.split_once('\t') {
            format!("{} -> {}", orig_path, new_path)
        } else {
            rest.to_string()
        };
        return Some((staged, false, format!("{} {}", xy.replace('.', " "), display)));
    }
    if line.starts_with("u ") {
        // u <XY> <sub> <m1> <m2> <m3> <mW> <h1> <h2> <h3> <path>
        let mut it = line.splitn(11, ' ');
        let _tag = it.next()?;
        let xy = it.next()?;
        let path = it.nth(8)?;
        return Some((false, false, format!("{} {}", xy.replace('.', " "), path)));
    }
    if let Some(rest) = line.strip_prefix("? ") {
        return Some((false, true, format!("?? {}", rest)));
    }
    None
}

pub fn is_git_repo_dir(path: &Path) -> bool {
    path.join(".git").exists()
}

pub fn find_enclosing_repo(path: &Path) -> Option<PathBuf> {
    let mut cur = if path.is_dir() {
        path.to_path_buf()
    } else {
        path.parent()?.to_path_buf()
    };
    let home = home_dir();
    for _ in 0..16 {
        if is_git_repo_dir(&cur) {
            return Some(cur);
        }
        let Some(parent) = cur.parent() else {
            break;
        };
        if parent == cur {
            break;
        }
        cur = parent.to_path_buf();
        if cur == Path::new("/") && !is_git_repo_dir(&home) {
            break;
        }
    }
    None
}

pub fn inspect_repo(repo_path: &Path, include_details: bool) -> Option<GitInfo> {
    let root = if is_git_repo_dir(repo_path) {
        repo_path.to_path_buf()
    } else {
        find_enclosing_repo(repo_path)?
    };

    let mut status_cmd = git_cmd(&root);
    status_cmd.args(["status", "--porcelain=v2", "--branch"]);
    let proc = run_command_timeout(&mut status_cmd, Duration::from_secs(5)).ok()?;
    if !proc.status.success() {
        return None;
    }

    let stdout = String::from_utf8_lossy(&proc.stdout);
    let mut branch = "HEAD".to_string();
    let mut ahead = 0usize;
    let mut behind = 0usize;
    let mut staged = 0usize;
    let mut untracked = 0usize;
    let mut remote = String::new();
    let mut short_status = Vec::new();

    for line in stdout.lines() {
        if let Some(rest) = line.strip_prefix("# branch.head ") {
            let val = rest.trim();
            branch = if val == "(detached)" {
                "detached".to_string()
            } else {
                val.to_string()
            };
        } else if let Some(rest) = line.strip_prefix("# branch.upstream ") {
            if let Some((r, _)) = rest.trim().split_once('/') {
                remote = r.to_string();
            }
        } else if let Some(rest) = line.strip_prefix("# branch.ab ") {
            for tok in rest.split_whitespace() {
                if let Some(a) = tok.strip_prefix('+') {
                    ahead = a.parse().unwrap_or(0);
                } else if let Some(b) = tok.strip_prefix('-') {
                    behind = b.parse().unwrap_or(0);
                }
            }
        } else if let Some((is_staged, is_untracked, entry_line)) = parse_porcelain_v2_entry(line) {
            if is_staged {
                staged += 1;
            }
            if is_untracked {
                untracked += 1;
            }
            short_status.push(entry_line);
        }
    }

    let dirty = short_status.len();
    let mut recent_commits = Vec::new();

    if include_details {
        if remote.is_empty() {
            let mut rcmd = git_cmd(&root);
            rcmd.arg("remote");
            if let Ok(rproc) = run_command_timeout(&mut rcmd, Duration::from_secs(4)) {
                if rproc.status.success() {
                    let remotes: Vec<String> = String::from_utf8_lossy(&rproc.stdout)
                        .lines()
                        .map(|s| s.trim().to_string())
                        .filter(|s| !s.is_empty())
                        .collect();
                    if remotes.iter().any(|r| r == "origin") {
                        remote = "origin".to_string();
                    } else if let Some(first) = remotes.first() {
                        remote = first.clone();
                    }
                }
            }
        }
        let mut lcmd = git_cmd(&root);
        lcmd.args(["log", "-n", "4", "--oneline", "--no-decorate"]);
        if let Ok(lproc) = run_command_timeout(&mut lcmd, Duration::from_secs(4)) {
            if lproc.status.success() {
                recent_commits = String::from_utf8_lossy(&lproc.stdout)
                    .lines()
                    .map(|l| l.trim().to_string())
                    .filter(|l| !l.is_empty())
                    .collect();
            }
        }
    }

    Some(GitInfo {
        is_repo: true,
        root,
        branch,
        dirty,
        staged,
        untracked,
        ahead,
        behind,
        remote,
        short_status,
        recent_commits,
        fetched_at: Instant::now(),
    })
}

struct GitCacheInner {
    cache: HashMap<(PathBuf, bool), GitInfo>,
    inflight: HashSet<(PathBuf, bool)>,
}

pub struct GitCache {
    ttl: Duration,
    inner: Arc<Mutex<GitCacheInner>>,
    on_update: Arc<dyn Fn() + Send + Sync>,
}

impl GitCache {
    pub fn new(on_update: Arc<dyn Fn() + Send + Sync>) -> Self {
        Self {
            ttl: Duration::from_secs(12),
            inner: Arc::new(Mutex::new(GitCacheInner {
                cache: HashMap::new(),
                inflight: HashSet::new(),
            })),
            on_update,
        }
    }

    pub fn get(&self, repo_path: &Path, include_details: bool) -> Option<GitInfo> {
        let key = (repo_path.to_path_buf(), include_details);
        let now = Instant::now();
        {
            let mut guard = self.inner.lock().unwrap();
            if let Some(cached) = guard.cache.get(&key) {
                if now.duration_since(cached.fetched_at) < self.ttl {
                    return Some(cached.clone());
                }
            }
            let fallback = guard
                .cache
                .get(&key)
                .cloned()
                .or_else(|| {
                    if include_details {
                        guard.cache.get(&(repo_path.to_path_buf(), false)).cloned()
                    } else {
                        None
                    }
                });
            if guard.inflight.contains(&key) {
                return fallback;
            }
            guard.inflight.insert(key.clone());

            let inner = Arc::clone(&self.inner);
            let cb = Arc::clone(&self.on_update);
            let rp = repo_path.to_path_buf();
            thread::spawn(move || {
                let info = inspect_repo(&rp, include_details);
                {
                    let mut g = inner.lock().unwrap();
                    if let Some(gi) = info {
                        g.cache.insert((rp.clone(), include_details), gi.clone());
                        if include_details {
                            g.cache.insert((rp.clone(), false), gi);
                        }
                    }
                    g.inflight.remove(&(rp, include_details));
                }
                (cb)();
            });
            fallback
        }
    }

    pub fn invalidate(&self, repo_path: Option<&Path>) {
        let mut guard = self.inner.lock().unwrap();
        match repo_path {
            None => guard.cache.clear(),
            Some(rp) => guard.cache.retain(|k, _| k.0 != rp),
        }
    }
}

fn short_err(out: &std::process::Output, fallback: &str) -> String {
    let err = String::from_utf8_lossy(&out.stderr);
    let std = String::from_utf8_lossy(&out.stdout);
    let txt = if !err.trim().is_empty() {
        err.trim()
    } else {
        std.trim()
    };
    if txt.is_empty() {
        fallback.to_string()
    } else {
        txt.lines()
            .last()
            .unwrap_or(fallback)
            .trim()
            .chars()
            .take(120)
            .collect()
    }
}

pub fn commit_and_push(repo_path: &Path, message: &str, stage_all: bool) -> (bool, String) {
    let Some(info) = inspect_repo(repo_path, true) else {
        return (false, "No es un repositorio Git válido".to_string());
    };
    let root = info.root;
    let name = root
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();

    if info.dirty > 0 {
        let msg = message.trim();
        if msg.is_empty() {
            return (
                false,
                "El mensaje de commit no puede estar vacío".to_string(),
            );
        }
        if stage_all {
            let mut acmd = git_cmd(&root);
            acmd.args(["add", "-A"]);
            match run_command_timeout(&mut acmd, Duration::from_secs(15)) {
                Ok(p) if p.status.success() => {}
                Ok(p) => return (false, format!("git add falló: {}", short_err(&p, "error"))),
                Err(e) => return (false, format!("git add falló: {}", e)),
            }
        }
        let mut ccmd = git_cmd(&root);
        ccmd.args(["commit", "-m", msg]);
        match run_command_timeout(&mut ccmd, Duration::from_secs(15)) {
            Ok(p) if p.status.success() => {}
            Ok(p) => return (false, format!("git commit falló: {}", short_err(&p, "error"))),
            Err(e) => return (false, format!("git commit falló: {}", e)),
        }
    } else if info.ahead == 0 {
        return (true, "Ya está al día con el remoto".to_string());
    }

    let mut up_cmd = git_cmd(&root);
    up_cmd.args(["rev-parse", "--abbrev-ref", "--symbolic-full-name", "@{u}"]);
    let has_up = run_command_timeout(&mut up_cmd, Duration::from_secs(4))
        .map(|o| o.status.success())
        .unwrap_or(false);

    let push_res = if has_up {
        let mut pcmd = git_cmd(&root);
        pcmd.arg("push");
        run_command_timeout(&mut pcmd, Duration::from_secs(45))
    } else {
        let rem = if info.remote.is_empty() {
            "origin"
        } else {
            info.remote.as_str()
        };
        let mut pcmd = git_cmd(&root);
        pcmd.args(["push", "-u", rem, &info.branch]);
        run_command_timeout(&mut pcmd, Duration::from_secs(45))
    };

    match push_res {
        Ok(p) if p.status.success() => {
            if info.dirty > 0 {
                (
                    true,
                    format!("✓ Commit y push en {} ({})", name, info.branch),
                )
            } else {
                (
                    true,
                    format!("✓ Push completado en {} ({})", name, info.branch),
                )
            }
        }
        Ok(p) => (
            false,
            format!(
                "git push falló: {}",
                short_err(&p, "sin conexión o rechazado")
            ),
        ),
        Err(e) => (false, format!("git push falló: {}", e)),
    }
}

pub fn pull_repo(repo_path: &Path) -> (bool, String) {
    let Some(info) = inspect_repo(repo_path, false) else {
        return (false, "No es un repositorio Git válido".to_string());
    };
    let name = info
        .root
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let mut pl_cmd = git_cmd(&info.root);
    pl_cmd.args(["pull", "--ff-only"]);
    let proc = match run_command_timeout(&mut pl_cmd, Duration::from_secs(45)) {
        Ok(p) => p,
        Err(e) => return (false, format!("git pull falló: {}", e)),
    };
    if !proc.status.success() {
        return (
            false,
            format!("git pull falló: {}", short_err(&proc, "error")),
        );
    }
    let out = String::from_utf8_lossy(&proc.stdout);
    let summary = out
        .trim()
        .lines()
        .last()
        .unwrap_or("Actualizado")
        .trim()
        .to_string();
    if summary.contains("Already up to date") {
        (true, format!("{} ya está al día", name))
    } else {
        (
            true,
            format!(
                "✓ Pull en {}: {}",
                name,
                summary.chars().take(60).collect::<String>()
            ),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_porcelain_v2_spaces_and_renames() {
        let l1 = "1 .M N... 100644 100644 100644 7898192 7898192 dir with space/my doc.tex";
        let (st1, un1, s1) = parse_porcelain_v2_entry(l1).unwrap();
        assert!(!st1 && !un1);
        assert_eq!(s1, " M dir with space/my doc.tex");

        let l2 = "2 R. N... 100644 100644 100644 ce01362 ce01362 R100 new name.txt\told name.txt";
        let (st2, un2, s2) = parse_porcelain_v2_entry(l2).unwrap();
        assert!(st2 && !un2);
        assert_eq!(s2, "R  old name.txt -> new name.txt");

        let lu = "u UU N... 100644 100644 100644 100644 111 222 333 conflict file.md";
        let (_, _, su) = parse_porcelain_v2_entry(lu).unwrap();
        assert_eq!(su, "UU conflict file.md");

        let lq = "? untracked file with spaces.rs";
        let (stq, unq, sq) = parse_porcelain_v2_entry(lq).unwrap();
        assert!(!stq && unq);
        assert_eq!(sq, "?? untracked file with spaces.rs");
    }
}
