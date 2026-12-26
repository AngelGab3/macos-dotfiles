use chrono::Local;
use regex::Regex;
use sequoia_core::cache::cached_call;
use sequoia_core::config::{expand_path, AppConfig};
use sequoia_core::macos::{resolve_bin, run_command_timeout};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

fn short_rel(raw: &str) -> String {
    raw.trim()
        .replace(" hours ago", "h")
        .replace(" hour ago", "h")
        .replace(" minutes ago", "m")
        .replace(" minute ago", "m")
        .replace(" days ago", "d")
        .replace(" day ago", "d")
        .replace(" weeks ago", "w")
        .replace(" week ago", "w")
        .replace(" months ago", "mo")
        .replace(" month ago", "mo")
        .replace(" seconds ago", "s")
}

fn resolve_repo_path(raw: &str) -> PathBuf {
    let p = expand_path(raw);
    if p.exists() {
        return p;
    }
    let trimmed = p.to_string_lossy().trim_end_matches(' ').to_string();
    let alt = PathBuf::from(trimmed);
    if alt.exists() {
        return alt;
    }
    p
}

fn count_tex_pdf_recursive(dir: &Path, tex_count: &mut usize, pdf_count: &mut usize) {
    let Ok(rd) = fs::read_dir(dir) else {
        return;
    };
    for entry in rd.flatten() {
        let name = entry.file_name();
        let name_str = name.to_string_lossy();
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        if ft.is_dir() {
            if name_str == ".git" {
                continue;
            }
            count_tex_pdf_recursive(&entry.path(), tex_count, pdf_count);
        } else {
            let low = name_str.to_lowercase();
            if low.ends_with(".tex") {
                *tex_count += 1;
            } else if low.ends_with(".pdf") {
                *pdf_count += 1;
            }
        }
    }
}

pub fn fetch_geometry(cfg: &AppConfig) -> Value {
    let repo = resolve_repo_path(&cfg.geometry_repo);
    if !repo.exists() {
        return json!({"exists": false, "path": repo.to_string_lossy()});
    }

    let mut published = 0usize;
    let mut in_prep = 0usize;
    let mut last_published = String::new();
    let mut next_session = String::new();

    let readme = repo.join("README.md");
    if let Ok(text) = fs::read_to_string(&readme) {
        let strip_md_re = Regex::new(r"[`*]").unwrap();
        let strip_math_re = Regex::new(r"\$.*?\$").unwrap();
        let multi_sp_re = Regex::new(r"\s{2,}").unwrap();

        for line in text.lines() {
            if !line.starts_with('|') || !line.contains("Módulo") {
                continue;
            }
            let cols: Vec<&str> = line
                .trim_matches('|')
                .split('|')
                .map(|c| c.trim())
                .collect();
            if cols.len() < 6 {
                continue;
            }
            if line.contains("Publicad") {
                published += 1;
                let pos = strip_md_re.replace_all(cols[2], "").trim().to_string();
                let topic = strip_math_re.replace_all(cols[3], "").trim().to_string();
                let topic = multi_sp_re.replace_all(&topic, " ").to_string();
                last_published = format!("{} · {}", pos, topic);
            } else if line.contains("En preparación") {
                in_prep += 1;
                if next_session.is_empty() {
                    let pos = strip_md_re.replace_all(cols[2], "").trim().to_string();
                    let topic = strip_math_re.replace_all(cols[3], "").trim().to_string();
                    let topic = multi_sp_re.replace_all(&topic, " ").to_string();
                    next_session = format!("{} · {}", pos, topic);
                }
            }
        }
    }

    let mut tex_count = 0usize;
    let mut pdf_count = 0usize;
    count_tex_pdf_recursive(&repo, &mut tex_count, &mut pdf_count);

    let mut last_hash = String::new();
    let mut last_msg = String::new();
    let mut last_rel = String::new();
    let mut dirty = 0usize;
    let mut ahead = 0usize;
    let mut branch = "main".to_string();

    let mut log_cmd = Command::new("git");
    log_cmd.args(["-C", &repo.to_string_lossy(), "log", "-1", "--format=%h||%s||%cr"]);
    if let Ok(log_proc) = run_command_timeout(&mut log_cmd, Duration::from_secs(4)) {
        if log_proc.status.success() {
            let stdout = String::from_utf8_lossy(&log_proc.stdout);
            let parts: Vec<&str> = stdout.trim().splitn(3, "||").collect();
            if parts.len() == 3 {
                last_hash = parts[0].trim().to_string();
                last_msg = parts[1].trim().to_string();
                last_rel = short_rel(parts[2]);
            }
        }
    }

    let mut st_cmd = Command::new("git");
    st_cmd.args(["-C", &repo.to_string_lossy(), "status", "-sb", "--porcelain"]);
    if let Ok(st_proc) = run_command_timeout(&mut st_cmd, Duration::from_secs(4)) {
        if st_proc.status.success() {
            let stdout = String::from_utf8_lossy(&st_proc.stdout);
            let lines: Vec<&str> = stdout.lines().collect();
            if let Some(head) = lines.first().filter(|l| l.starts_with("##")) {
                let br_re = Regex::new(r"##\s+([^\.\s]+)").unwrap();
                let ah_re = Regex::new(r"ahead (\d+)").unwrap();
                if let Some(c) = br_re.captures(head) {
                    branch = c[1].to_string();
                }
                if let Some(c) = ah_re.captures(head) {
                    ahead = c[1].parse().unwrap_or(0);
                }
                dirty = lines.iter().skip(1).filter(|l| !l.trim().is_empty()).count();
            }
        }
    }

    let total = published + in_prep;
    let pct = if total > 0 {
        (((published as f64) / (total as f64)) * 100.0).round() as usize
    } else {
        0
    };

    json!({
        "exists": true,
        "path": repo.to_string_lossy(),
        "branch": branch,
        "published": published,
        "in_prep": in_prep,
        "total": total,
        "pct": pct,
        "last_published": last_published,
        "next_session": next_session,
        "tex_count": tex_count,
        "pdf_count": pdf_count,
        "last_hash": last_hash,
        "last_msg": last_msg,
        "last_rel": last_rel,
        "dirty": dirty,
        "ahead": ahead,
    })
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GithubPayload {
    pub user: String,
    pub total: i64,
    pub streak: i64,
    pub weeks: Vec<Vec<i64>>,
    pub updated_at: String,
}

pub fn default_github(cfg: &AppConfig) -> GithubPayload {
    GithubPayload {
        user: if cfg.github_user.is_empty() {
            "AngelGab3".to_string()
        } else {
            cfg.github_user.clone()
        },
        total: 0,
        streak: 0,
        weeks: Vec::new(),
        updated_at: "--:--".to_string(),
    }
}

pub fn fetch_github_contributions(cfg: &AppConfig) -> Result<GithubPayload, String> {
    let user = if cfg.github_user.is_empty() {
        "AngelGab3"
    } else {
        cfg.github_user.as_str()
    };
    let gh_bin = resolve_bin("gh", &["/opt/homebrew/bin/gh"]);
    let query = format!(
        "query {{ user(login: \"{}\") {{ contributionsCollection {{ contributionCalendar {{ totalContributions weeks {{ contributionDays {{ contributionCount date }} }} }} }} }} }}",
        user
    );
    let mut gh_cmd = Command::new(gh_bin);
    gh_cmd.args(["api", "graphql", "-f", &format!("query={}", query)]);
    let proc = run_command_timeout(&mut gh_cmd, Duration::from_secs(10)).map_err(|e| e.to_string())?;
    if !proc.status.success() {
        let err = String::from_utf8_lossy(&proc.stderr).trim().to_string();
        return Err(if err.is_empty() {
            "gh api failed".to_string()
        } else {
            err
        });
    }
    let payload: Value = serde_json::from_slice(&proc.stdout).map_err(|e| e.to_string())?;
    let cal = payload
        .pointer("/data/user/contributionsCollection/contributionCalendar")
        .ok_or_else(|| "missing contributionCalendar".to_string())?;
    let all_weeks = cal
        .get("weeks")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();

    let mut flat_days: Vec<(i64, String)> = Vec::new();
    for w in &all_weeks {
        if let Some(days) = w.get("contributionDays").and_then(|v| v.as_array()) {
            for d in days {
                let cnt = d
                    .get("contributionCount")
                    .and_then(|v| v.as_i64())
                    .unwrap_or(0);
                let dt = d
                    .get("date")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                flat_days.push((cnt, dt));
            }
        }
    }

    let today_iso = Local::now().format("%Y-%m-%d").to_string();
    let mut streak = 0i64;
    for (cnt, dt) in flat_days.iter().rev() {
        if *cnt > 0 {
            streak += 1;
        } else if dt == &today_iso {
            continue;
        } else {
            break;
        }
    }

    let start_idx = all_weeks.len().saturating_sub(14);
    let weeks_compact: Vec<Vec<i64>> = all_weeks[start_idx..]
        .iter()
        .map(|w| {
            w.get("contributionDays")
                .and_then(|v| v.as_array())
                .map(|days| {
                    days.iter()
                        .map(|d| {
                            d.get("contributionCount")
                                .and_then(|v| v.as_i64())
                                .unwrap_or(0)
                        })
                        .collect()
                })
                .unwrap_or_default()
        })
        .collect();

    Ok(GithubPayload {
        user: user.to_string(),
        total: cal
            .get("totalContributions")
            .and_then(|v| v.as_i64())
            .unwrap_or(0),
        streak,
        weeks: weeks_compact,
        updated_at: Local::now().format("%H:%M").to_string(),
    })
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LocalRepoInfo {
    pub name: String,
    pub path: String,
    pub branch: String,
    pub dirty: usize,
    pub ahead: usize,
    pub last_rel: String,
}

pub fn fetch_local_repos(cfg: &AppConfig) -> Vec<LocalRepoInfo> {
    let br_re = Regex::new(r"##\s+([^\.\s]+)").unwrap();
    let ah_re = Regex::new(r"ahead (\d+)").unwrap();
    let mut result = Vec::new();

    for raw in &cfg.local_repos {
        let p = resolve_repo_path(raw);
        if !p.exists() {
            continue;
        }
        let name = p
            .file_name()
            .map(|s| s.to_string_lossy().trim().to_string())
            .unwrap_or_default();
        let p_str = p.to_string_lossy().into_owned();
        let mut branch = "main".to_string();
        let mut dirty = 0usize;
        let mut ahead = 0usize;
        let mut last_rel = String::new();

        let mut st_cmd = Command::new("git");
        st_cmd.args(["-C", &p_str, "status", "-sb", "--porcelain"]);
        if let Ok(st) = run_command_timeout(&mut st_cmd, Duration::from_secs(4)) {
            if st.status.success() {
                let out = String::from_utf8_lossy(&st.stdout);
                let lines: Vec<&str> = out.lines().collect();
                if let Some(head) = lines.first().filter(|l| l.starts_with("##")) {
                    if let Some(c) = br_re.captures(head) {
                        branch = c[1].to_string();
                    }
                    if let Some(c) = ah_re.captures(head) {
                        ahead = c[1].parse().unwrap_or(0);
                    }
                    dirty = lines.iter().skip(1).filter(|l| !l.trim().is_empty()).count();
                }
            }
        }
        let mut lg_cmd = Command::new("git");
        lg_cmd.args(["-C", &p_str, "log", "-1", "--format=%cr"]);
        if let Ok(lg) = run_command_timeout(&mut lg_cmd, Duration::from_secs(4)) {
            if lg.status.success() {
                last_rel = short_rel(&String::from_utf8_lossy(&lg.stdout));
            }
        }

        result.push(LocalRepoInfo {
            name,
            path: p_str,
            branch,
            dirty,
            ahead,
            last_rel,
        });
    }
    result
}

pub fn build_right_payload(cfg: &AppConfig, force_mod: &str) -> Value {
    let geometry = cached_call(
        "geometry",
        120.0,
        matches!(force_mod, "geometry" | "all"),
        || Ok::<_, ()>(fetch_geometry(cfg)),
    )
    .unwrap();

    let gh = cached_call(
        "github",
        1800.0,
        matches!(force_mod, "github" | "all"),
        || fetch_github_contributions(cfg),
    )
    .unwrap_or_else(|_| default_github(cfg));

    let repos = cached_call(
        "local_repos",
        60.0,
        matches!(force_mod, "github" | "repos" | "all"),
        || Ok::<_, ()>(fetch_local_repos(cfg)),
    )
    .unwrap();

    json!({
        "theme": sequoia_core::load_theme(),
        "geometry": geometry,
        "github": gh,
        "repos": repos,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn test_short_rel_and_default_github() {
        assert_eq!(short_rel(" 3 hours ago "), "3h");
        assert_eq!(short_rel("1 hour ago"), "1h");
        assert_eq!(short_rel("12 minutes ago"), "12m");
        assert_eq!(short_rel("1 day ago"), "1d");
        assert_eq!(short_rel("2 weeks ago"), "2w");
        assert_eq!(short_rel("4 months ago"), "4mo");
        assert_eq!(short_rel("15 seconds ago"), "15s");

        let def = default_github(&AppConfig::default());
        assert_eq!(def.user, "AngelGab3");
        assert_eq!(def.updated_at, "--:--");

        let custom = default_github(&AppConfig {
            github_user: "octocat".into(),
            ..AppConfig::default()
        });
        assert_eq!(custom.user, "octocat");
    }

    #[test]
    fn test_count_tex_pdf_skips_git() {
        let unique = format!(
            "sequoia-fetch-right-test-{}",
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        );
        let dir = std::env::temp_dir().join(unique);
        fs::create_dir_all(dir.join("sub")).unwrap();
        fs::create_dir_all(dir.join(".git")).unwrap();
        fs::write(dir.join("main.tex"), "").unwrap();
        fs::write(dir.join("sub/notes.TEX"), "").unwrap();
        fs::write(dir.join("sub/out.pdf"), "").unwrap();
        fs::write(dir.join(".git/ignored.tex"), "").unwrap();
        fs::write(dir.join(".git/ignored.pdf"), "").unwrap();

        let (mut tex, mut pdf) = (0, 0);
        count_tex_pdf_recursive(&dir, &mut tex, &mut pdf);
        assert_eq!(tex, 2);
        assert_eq!(pdf, 1);

        let _ = fs::remove_dir_all(&dir);
    }
}
