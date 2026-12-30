//! Lightweight ETag-gated GitHub repository update watcher for Ada.
//!
//! Monitors owned and collaborator repositories for the authenticated `gh` user
//! (default `AngelGab3`). Uses real-time GitHub APIs (`sort=pushed`, `/commits`,
//! `/issues`, `/issues/comments`) instead of the laggy `/events` endpoint.
//!
//! Self-updates produce silent clickable banners; collaborator updates also
//! request spoken delivery from Ada unless focus/Pomodoro mode is active.

use crate::exec::{run_cmd_timeout, AdaConfig};
use crate::whatsapp_watch::{default_focus_mode_path, is_focus_mode_active};
use sequoia_core::config::home_dir;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::Duration;

const GITHUB_API_BASE: &str = "https://api.github.com";
const MAX_SEEN_EVENT_IDS: usize = 200;
const MAX_CHANGED_REPOS_PER_CYCLE: usize = 8;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RepoWatchEntry {
    #[serde(default)]
    pub pushed_at: String,
    #[serde(default)]
    pub updated_at: String,
    #[serde(default)]
    pub default_branch: String,
    #[serde(default)]
    pub last_commit_sha: String,
    #[serde(default)]
    pub events_etag: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct GitHubWatchState {
    #[serde(default)]
    pub user: String,
    #[serde(default)]
    pub repos_etag: String,
    #[serde(default)]
    pub repos: BTreeMap<String, RepoWatchEntry>,
    #[serde(default)]
    pub seen_event_ids: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitHubNotification {
    pub id: String,
    pub title: String,
    pub subtitle: String,
    pub body: String,
    pub url: String,
    pub speak: String,
    pub is_self: bool,
}

pub fn default_state_path() -> PathBuf {
    home_dir()
        .join(".cache")
        .join("sequoia-ada")
        .join("github_watch_state.json")
}

pub fn load_state(path: &Path) -> GitHubWatchState {
    let raw = match fs::read_to_string(path) {
        Ok(s) => s,
        Err(_) => return GitHubWatchState::default(),
    };
    serde_json::from_str(&raw).unwrap_or_default()
}

pub fn save_state(path: &Path, state: &GitHubWatchState) {
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let tmp = path.with_extension("json.tmp");
    if let Ok(serialized) = serde_json::to_string_pretty(state) {
        if fs::write(&tmp, serialized).is_ok() {
            let _ = fs::rename(&tmp, path);
        }
    }
}

fn truncate_chars(s: &str, max_chars: usize) -> String {
    let clean = s.lines().next().unwrap_or("").trim();
    let count = clean.chars().count();
    if count <= max_chars {
        return clean.to_string();
    }
    let mut out: String = clean.chars().take(max_chars.saturating_sub(1)).collect();
    out = out.trim_end().to_string();
    out.push('…');
    out
}

fn repo_short_name(full_name: &str) -> &str {
    full_name.rsplit('/').next().unwrap_or(full_name)
}

fn record_seen_id(state: &mut GitHubWatchState, id: &str) {
    if id.is_empty() {
        return;
    }
    if state.seen_event_ids.iter().any(|x| x == id) {
        return;
    }
    state.seen_event_ids.push(id.to_string());
    if state.seen_event_ids.len() > MAX_SEEN_EVENT_IDS {
        let overflow = state.seen_event_ids.len() - MAX_SEEN_EVENT_IDS;
        state.seen_event_ids.drain(0..overflow);
    }
}

fn commit_timestamp(c: &Value) -> &str {
    c.get("commit")
        .and_then(|v| v.get("committer"))
        .and_then(|v| v.get("date"))
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .or_else(|| {
            c.get("commit")
                .and_then(|v| v.get("author"))
                .and_then(|v| v.get("date"))
                .and_then(|v| v.as_str())
        })
        .unwrap_or("")
}

fn commit_actor(c: &Value) -> &str {
    c.get("author")
        .and_then(|v| v.get("login"))
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .or_else(|| {
            c.get("commit")
                .and_then(|v| v.get("author"))
                .and_then(|v| v.get("name"))
                .and_then(|v| v.as_str())
        })
        .unwrap_or("Alguien")
        .trim()
}

/// Extract a single notification from `/repos/{owner}/{repo}/commits` strictly newer than `prev_pushed_at`.
/// Returns `(Option<GitHubNotification>, newest_sha)`.
pub fn parse_commits_since(
    commits: &[Value],
    full_name: &str,
    default_branch: &str,
    prev_pushed_at: &str,
    prev_sha: &str,
    state: &mut GitHubWatchState,
    focus_active: bool,
    assistant_busy: bool,
) -> (Option<GitHubNotification>, String) {
    let newest_sha = commits
        .first()
        .and_then(|c| c.get("sha"))
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();

    let seen: HashSet<String> = state.seen_event_ids.iter().cloned().collect();
    let mut fresh: Vec<&Value> = Vec::new();

    for c in commits {
        let sha = c.get("sha").and_then(|v| v.as_str()).unwrap_or("").trim();
        if sha.is_empty() {
            continue;
        }
        if !prev_sha.is_empty() && sha == prev_sha {
            break;
        }
        let date = commit_timestamp(c);
        if !prev_pushed_at.is_empty() && !date.is_empty() && date <= prev_pushed_at {
            continue;
        }
        let key = format!("commit:{}", sha);
        if seen.contains(&key) {
            continue;
        }
        fresh.push(c);
    }

    if fresh.is_empty() {
        return (None, newest_sha);
    }

    for c in &fresh {
        if let Some(sha) = c.get("sha").and_then(|v| v.as_str()) {
            record_seen_id(state, &format!("commit:{}", sha));
        }
    }

    let head = fresh[0];
    let sha = head.get("sha").and_then(|v| v.as_str()).unwrap_or("");
    let actor = commit_actor(head);
    let msg = head
        .get("commit")
        .and_then(|v| v.get("message"))
        .and_then(|v| v.as_str())
        .map(|m| truncate_chars(m, 78))
        .unwrap_or_else(|| "Nuevo commit".to_string());
    let url = head
        .get("html_url")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string())
        .unwrap_or_else(|| format!("https://github.com/{}/commit/{}", full_name, sha));

    let repo_short = repo_short_name(full_name);
    let branch = if default_branch.trim().is_empty() {
        "main"
    } else {
        default_branch.trim()
    };
    let is_self = !state.user.is_empty() && actor.eq_ignore_ascii_case(&state.user);
    let can_speak = !is_self && !focus_active && !assistant_busy;

    let extra = fresh.len().saturating_sub(1);
    let subtitle = if extra > 0 {
        format!("Push en {} (+{} commits)", branch, extra)
    } else {
        format!("Push en {}", branch)
    };
    let body = format!("{}: {}", actor, msg);
    let spoken = if can_speak {
        format!("{} actualizó {} en {}: {}.", actor, repo_short, branch, msg)
    } else {
        String::new()
    };

    (
        Some(GitHubNotification {
            id: format!("commit:{}", sha),
            title: format!("GitHub · {}", repo_short),
            subtitle,
            body,
            url,
            speak: spoken,
            is_self,
        }),
        newest_sha,
    )
}

/// Convert a GitHub issue or pull request item (from `/repos/{owner}/{repo}/issues?since=...`).
pub fn parse_issue_or_pr_update(
    item: &Value,
    full_name: &str,
    prev_updated_at: &str,
    state: &mut GitHubWatchState,
    focus_active: bool,
    assistant_busy: bool,
) -> Option<GitHubNotification> {
    let updated_at = item.get("updated_at").and_then(|v| v.as_str()).unwrap_or("");
    if updated_at.is_empty() || (!prev_updated_at.is_empty() && updated_at <= prev_updated_at) {
        return None;
    }
    let num = item.get("number").and_then(|v| v.as_u64()).unwrap_or(0);
    if num == 0 {
        return None;
    }
    let dedup_key = format!("issue:{}:{}:{}", full_name, num, updated_at);
    if state.seen_event_ids.iter().any(|x| x == &dedup_key) {
        return None;
    }
    record_seen_id(state, &dedup_key);

    let is_pr = item.get("pull_request").is_some();
    let pr_merged = item
        .get("pull_request")
        .and_then(|p| p.get("merged_at"))
        .and_then(|v| v.as_str())
        .map(|s| !s.is_empty())
        .unwrap_or(false);
    let item_state = item.get("state").and_then(|v| v.as_str()).unwrap_or("open");
    let created_at = item.get("created_at").and_then(|v| v.as_str()).unwrap_or("");
    let verb = if pr_merged {
        "mergeó"
    } else if item_state == "closed" {
        "cerró"
    } else if created_at == updated_at {
        "abrió"
    } else {
        "actualizó"
    };
    let actor = item
        .get("user")
        .and_then(|u| u.get("login"))
        .and_then(|v| v.as_str())
        .unwrap_or("Alguien")
        .trim();
    let title = truncate_chars(
        item.get("title").and_then(|v| v.as_str()).unwrap_or("Actualización"),
        70,
    );
    let url = item
        .get("html_url")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string())
        .unwrap_or_else(|| format!("https://github.com/{}", full_name));

    let repo_short = repo_short_name(full_name);
    let is_self = !state.user.is_empty() && actor.eq_ignore_ascii_case(&state.user);
    let can_speak = !is_self && !focus_active && !assistant_busy;
    let subtitle = if is_pr {
        format!("PR #{}", num)
    } else {
        format!("Issue #{}", num)
    };
    let kind_word = if is_pr { "un pull request" } else { "un issue" };
    let body = format!("{} {}: {}", actor, verb, title);
    let speak = if can_speak {
        format!("{} {} {} en {}: {}.", actor, verb, kind_word, repo_short, title)
    } else {
        String::new()
    };

    Some(GitHubNotification {
        id: dedup_key,
        title: format!("GitHub · {}", repo_short),
        subtitle,
        body,
        url,
        speak,
        is_self,
    })
}

/// Convert a GitHub issue/PR comment (from `/repos/{owner}/{repo}/issues/comments?since=...`).
pub fn parse_issue_comment(
    comment: &Value,
    full_name: &str,
    prev_updated_at: &str,
    state: &mut GitHubWatchState,
    focus_active: bool,
    assistant_busy: bool,
) -> Option<GitHubNotification> {
    let cid = comment.get("id").and_then(|v| v.as_u64()).unwrap_or(0);
    if cid == 0 {
        return None;
    }
    let updated_at = comment
        .get("updated_at")
        .or_else(|| comment.get("created_at"))
        .and_then(|v| v.as_str())
        .unwrap_or("");
    if !prev_updated_at.is_empty() && !updated_at.is_empty() && updated_at <= prev_updated_at {
        return None;
    }
    let dedup_key = format!("comment:{}", cid);
    if state.seen_event_ids.iter().any(|x| x == &dedup_key) {
        return None;
    }
    record_seen_id(state, &dedup_key);

    let actor = comment
        .get("user")
        .and_then(|u| u.get("login"))
        .and_then(|v| v.as_str())
        .unwrap_or("Alguien")
        .trim();
    let snippet = truncate_chars(
        comment.get("body").and_then(|v| v.as_str()).unwrap_or(""),
        75,
    );
    let url = comment
        .get("html_url")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string())
        .unwrap_or_else(|| format!("https://github.com/{}", full_name));

    let repo_short = repo_short_name(full_name);
    let is_self = !state.user.is_empty() && actor.eq_ignore_ascii_case(&state.user);
    let can_speak = !is_self && !focus_active && !assistant_busy;
    let body = if snippet.is_empty() {
        format!("{} dejó un comentario", actor)
    } else {
        format!("{}: {}", actor, snippet)
    };
    let speak = if can_speak {
        format!("{} comentó en {}.", actor, repo_short)
    } else {
        String::new()
    };

    Some(GitHubNotification {
        id: dedup_key,
        title: format!("GitHub · {}", repo_short),
        subtitle: "Nuevo comentario".to_string(),
        body,
        url,
        speak,
        is_self,
    })
}

fn fetch_gh_token() -> Option<String> {
    let res = run_cmd_timeout(&["gh", "auth", "token"], 6.0, None).ok()?;
    if res.status != 0 {
        return None;
    }
    let tok = res.stdout.trim().to_string();
    if tok.is_empty() {
        None
    } else {
        Some(tok)
    }
}

enum FetchOutcome {
    NotModified,
    Ok { etag: String, body: Value },
    Unauthorized,
    Error,
}

fn github_get_json(agent: &ureq::Agent, url: &str, token: &str, etag: &str) -> FetchOutcome {
    let mut req = agent
        .get(url)
        .set("Authorization", &format!("Bearer {}", token))
        .set("Accept", "application/vnd.github+json")
        .set("X-GitHub-Api-Version", "2022-11-28")
        .set("User-Agent", "sequoia-ada");
    if !etag.is_empty() {
        req = req.set("If-None-Match", etag);
    }
    match req.call() {
        Ok(resp) => {
            if resp.status() == 304 {
                return FetchOutcome::NotModified;
            }
            let new_etag = resp.header("etag").unwrap_or("").to_string();
            match resp.into_json::<Value>() {
                Ok(body) => FetchOutcome::Ok {
                    etag: new_etag,
                    body,
                },
                Err(_) => FetchOutcome::Error,
            }
        }
        Err(ureq::Error::Status(304, _)) => FetchOutcome::NotModified,
        Err(ureq::Error::Status(401, _)) => FetchOutcome::Unauthorized,
        Err(_) => FetchOutcome::Error,
    }
}

fn sleep_interruptible(stop: &AtomicBool, secs: u64) {
    let slices = secs.saturating_mul(2);
    for _ in 0..slices {
        if stop.load(Ordering::Relaxed) {
            return;
        }
        thread::sleep(Duration::from_millis(500));
    }
}

pub fn github_watcher_loop<F>(
    stop: Arc<AtomicBool>,
    busy: Arc<AtomicBool>,
    cfg: AdaConfig,
    emit: F,
) where
    F: Fn(Value),
{
    if !cfg.github_watch_enabled {
        return;
    }

    let state_path = default_state_path();
    let focus_path = cfg
        .focus_mode_path
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(default_focus_mode_path);
    let poll_secs = cfg.github_poll_seconds.clamp(15, 300);

    let agent = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(6))
        .timeout(Duration::from_secs(12))
        .build();

    let mut state = load_state(&state_path);
    let mut token: Option<String> = None;

    // Brief startup delay so Ada finishes warming up agy + TTS first.
    sleep_interruptible(&stop, 3);

    while !stop.load(Ordering::Relaxed) {
        if token.is_none() {
            token = fetch_gh_token();
        }
        let cur_token = match token.as_deref() {
            Some(t) => t.to_string(),
            None => {
                sleep_interruptible(&stop, poll_secs);
                continue;
            }
        };

        if state.user.trim().is_empty() {
            match github_get_json(&agent, &format!("{}/user", GITHUB_API_BASE), &cur_token, "") {
                FetchOutcome::Ok { body, .. } => {
                    let login = body
                        .get("login")
                        .and_then(|v| v.as_str())
                        .unwrap_or("AngelGab3")
                        .trim();
                    state.user = if login.is_empty() {
                        "AngelGab3".to_string()
                    } else {
                        login.to_string()
                    };
                    save_state(&state_path, &state);
                }
                FetchOutcome::Unauthorized => {
                    token = None;
                    sleep_interruptible(&stop, poll_secs);
                    continue;
                }
                _ => {
                    state.user = "AngelGab3".to_string();
                }
            }
        }

        let repos_url = format!(
            "{}/user/repos?affiliation=owner,collaborator&sort=pushed&direction=desc&per_page=50",
            GITHUB_API_BASE
        );
        match github_get_json(&agent, &repos_url, &cur_token, &state.repos_etag) {
            FetchOutcome::Unauthorized => {
                token = None;
            }
            FetchOutcome::NotModified | FetchOutcome::Error => {}
            FetchOutcome::Ok { etag, body } => {
                if !etag.is_empty() {
                    state.repos_etag = etag;
                }
                if let Some(arr) = body.as_array() {
                    let is_baseline = state.repos.is_empty();
                    let mut changed: Vec<(String, String, String, String)> = Vec::new();

                    for repo in arr {
                        let full_name = match repo.get("full_name").and_then(|v| v.as_str()) {
                            Some(n) if !n.trim().is_empty() => n.trim().to_string(),
                            _ => continue,
                        };
                        let pushed_at = repo
                            .get("pushed_at")
                            .and_then(|v| v.as_str())
                            .unwrap_or("")
                            .to_string();
                        let updated_at = repo
                            .get("updated_at")
                            .and_then(|v| v.as_str())
                            .unwrap_or("")
                            .to_string();
                        let default_branch = repo
                            .get("default_branch")
                            .and_then(|v| v.as_str())
                            .unwrap_or("main")
                            .to_string();

                        if is_baseline {
                            state.repos.insert(
                                full_name,
                                RepoWatchEntry {
                                    pushed_at,
                                    updated_at,
                                    default_branch,
                                    last_commit_sha: String::new(),
                                    events_etag: String::new(),
                                },
                            );
                        } else {
                            let prev = state.repos.get(&full_name);
                            let did_change = match prev {
                                None => true,
                                Some(p) => {
                                    (!pushed_at.is_empty() && pushed_at > p.pushed_at)
                                        || (!updated_at.is_empty() && updated_at > p.updated_at)
                                }
                            };
                            if did_change {
                                changed.push((full_name, pushed_at, updated_at, default_branch));
                            }
                        }
                    }

                    if is_baseline {
                        save_state(&state_path, &state);
                    } else if !changed.is_empty() {
                        let focus_active = is_focus_mode_active(&focus_path);
                        let assistant_busy = busy.load(Ordering::Relaxed);
                        let mut dirty = true;

                        for (full_name, pushed_at, updated_at, default_branch) in
                            changed.into_iter().take(MAX_CHANGED_REPOS_PER_CYCLE)
                        {
                            if stop.load(Ordering::Relaxed) {
                                break;
                            }
                            let prev = state.repos.get(&full_name).cloned().unwrap_or_default();
                            let push_changed = prev.pushed_at.is_empty()
                                || (!pushed_at.is_empty() && pushed_at > prev.pushed_at);
                            let update_changed = prev.updated_at.is_empty()
                                || (!updated_at.is_empty() && updated_at > prev.updated_at);
                            let mut new_sha = prev.last_commit_sha.clone();
                            let mut emit_list: Vec<GitHubNotification> = Vec::new();
                            let mut emitted_push = false;

                            // 1. Real-time commits API for pushes
                            if push_changed {
                                let commits_url = format!(
                                    "{}/repos/{}/commits?per_page=5",
                                    GITHUB_API_BASE, full_name
                                );
                                match github_get_json(&agent, &commits_url, &cur_token, "") {
                                    FetchOutcome::Unauthorized => {
                                        token = None;
                                        break;
                                    }
                                    FetchOutcome::Ok { body: c_body, .. } => {
                                        if let Some(c_arr) = c_body.as_array() {
                                            let (note_opt, newest_sha) = parse_commits_since(
                                                c_arr,
                                                &full_name,
                                                &default_branch,
                                                &prev.pushed_at,
                                                &prev.last_commit_sha,
                                                &mut state,
                                                focus_active,
                                                assistant_busy,
                                            );
                                            if !newest_sha.is_empty() {
                                                new_sha = newest_sha;
                                            }
                                            if let Some(note) = note_opt {
                                                emit_list.push(note);
                                                emitted_push = true;
                                            }
                                        }
                                    }
                                    _ => {}
                                }

                                // Fallback if push hit a non-default branch or commits API lagged
                                if !emitted_push && !prev.pushed_at.is_empty() && !pushed_at.is_empty() {
                                    let fb_key = format!("push:{}:{}", full_name, pushed_at);
                                    if !state.seen_event_ids.iter().any(|x| x == &fb_key) {
                                        record_seen_id(&mut state, &fb_key);
                                        let repo_short = repo_short_name(&full_name);
                                        emit_list.push(GitHubNotification {
                                            id: fb_key,
                                            title: format!("GitHub · {}", repo_short),
                                            subtitle: "Nuevo push".to_string(),
                                            body: format!("Actualización detectada en {}", repo_short),
                                            url: format!("https://github.com/{}", full_name),
                                            speak: String::new(),
                                            is_self: true,
                                        });
                                    }
                                }
                            }

                            // 2. Real-time Issues/PRs & Comments APIs
                            if update_changed && !prev.updated_at.is_empty() {
                                let issues_url = format!(
                                    "{}/repos/{}/issues?state=all&sort=updated&direction=desc&per_page=5&since={}",
                                    GITHUB_API_BASE, full_name, prev.updated_at
                                );
                                if let FetchOutcome::Ok { body: i_body, .. } =
                                    github_get_json(&agent, &issues_url, &cur_token, "")
                                {
                                    if let Some(i_arr) = i_body.as_array() {
                                        for item in i_arr.iter().rev() {
                                            if let Some(n) = parse_issue_or_pr_update(
                                                item,
                                                &full_name,
                                                &prev.updated_at,
                                                &mut state,
                                                focus_active,
                                                assistant_busy,
                                            ) {
                                                emit_list.push(n);
                                            }
                                        }
                                    }
                                }

                                let comments_url = format!(
                                    "{}/repos/{}/issues/comments?sort=updated&direction=desc&per_page=5&since={}",
                                    GITHUB_API_BASE, full_name, prev.updated_at
                                );
                                if let FetchOutcome::Ok { body: cm_body, .. } =
                                    github_get_json(&agent, &comments_url, &cur_token, "")
                                {
                                    if let Some(cm_arr) = cm_body.as_array() {
                                        for cm in cm_arr.iter().rev() {
                                            if let Some(n) = parse_issue_comment(
                                                cm,
                                                &full_name,
                                                &prev.updated_at,
                                                &mut state,
                                                focus_active,
                                                assistant_busy,
                                            ) {
                                                emit_list.push(n);
                                            }
                                        }
                                    }
                                }
                            }

                            for note in emit_list {
                                emit(json!({
                                    "event": "notify",
                                    "source": "github",
                                    "title": note.title,
                                    "subtitle": note.subtitle,
                                    "body": note.body,
                                    "url": note.url,
                                    "speak": note.speak,
                                }));
                            }

                            state.repos.insert(
                                full_name,
                                RepoWatchEntry {
                                    pushed_at,
                                    updated_at,
                                    default_branch,
                                    last_commit_sha: new_sha,
                                    events_etag: prev.events_etag,
                                },
                            );
                            dirty = true;
                        }

                        if dirty {
                            save_state(&state_path, &state);
                        }
                    }
                }
            }
        }

        sleep_interruptible(&stop, poll_secs);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_commits_since_and_speak_policy() {
        let mut state = GitHubWatchState {
            user: "AngelGab3".to_string(),
            ..Default::default()
        };
        let commits_self = vec![
            json!({
                "sha": "sha_new_1",
                "html_url": "https://github.com/AngelGab3/macos-dotfiles/commit/sha_new_1",
                "author": { "login": "AngelGab3" },
                "commit": {
                    "message": "fix(ada): real-time GitHub watcher\nextra line",
                    "committer": { "date": "2026-12-30T17:30:00Z" }
                }
            }),
            json!({
                "sha": "sha_old",
                "html_url": "https://github.com/AngelGab3/macos-dotfiles/commit/sha_old",
                "author": { "login": "AngelGab3" },
                "commit": {
                    "message": "older commit",
                    "committer": { "date": "2026-12-30T17:18:00Z" }
                }
            }),
        ];
        let (n1, newest) = parse_commits_since(
            &commits_self,
            "AngelGab3/macos-dotfiles",
            "main",
            "2026-12-30T17:18:12Z",
            "",
            &mut state,
            false,
            false,
        );
        let n1 = n1.expect("new self commit");
        assert_eq!(newest, "sha_new_1");
        assert_eq!(n1.title, "GitHub · macos-dotfiles");
        assert_eq!(n1.subtitle, "Push en main");
        assert_eq!(n1.body, "AngelGab3: fix(ada): real-time GitHub watcher");
        assert!(n1.is_self && n1.speak.is_empty());

        // Deduplicated on replay
        let (dup, _) = parse_commits_since(
            &commits_self,
            "AngelGab3/macos-dotfiles",
            "main",
            "2026-12-30T17:18:12Z",
            "",
            &mut state,
            false,
            false,
        );
        assert!(dup.is_none());

        // Multi-commit collaborator batch speaks when focus is off, silent when focus is on
        let commits_collab = vec![
            json!({
                "sha": "sha_c2",
                "html_url": "https://github.com/AngelGab3/Kandly/commit/sha_c2",
                "author": { "login": "octocat" },
                "commit": {
                    "message": "second feature",
                    "committer": { "date": "2026-12-30T17:40:00Z" }
                }
            }),
            json!({
                "sha": "sha_c1",
                "html_url": "https://github.com/AngelGab3/Kandly/commit/sha_c1",
                "author": { "login": "octocat" },
                "commit": {
                    "message": "first feature",
                    "committer": { "date": "2026-12-30T17:39:00Z" }
                }
            }),
        ];
        let (n2, _) = parse_commits_since(
            &commits_collab,
            "AngelGab3/Kandly",
            "main",
            "2026-12-30T17:18:12Z",
            "",
            &mut state,
            false,
            false,
        );
        let n2 = n2.expect("collab batch");
        assert_eq!(n2.subtitle, "Push en main (+1 commits)");
        assert_eq!(n2.speak, "octocat actualizó Kandly en main: second feature.");

        let mut state_focus = GitHubWatchState {
            user: "AngelGab3".to_string(),
            ..Default::default()
        };
        let (n2f, _) = parse_commits_since(
            &commits_collab,
            "AngelGab3/Kandly",
            "main",
            "2026-12-30T17:18:12Z",
            "",
            &mut state_focus,
            true,
            false,
        );
        assert!(n2f.expect("collab focus").speak.is_empty());
    }

    #[test]
    fn test_parse_issue_pr_and_comment_updates() {
        let mut state = GitHubWatchState {
            user: "AngelGab3".to_string(),
            ..Default::default()
        };
        let pr = json!({
            "number": 42,
            "title": "Add dark mode toggle",
            "state": "open",
            "created_at": "2026-12-30T18:00:00Z",
            "updated_at": "2026-12-30T18:00:00Z",
            "html_url": "https://github.com/AngelGab3/Kandly/pull/42",
            "user": { "login": "alice" },
            "pull_request": { "merged_at": null }
        });
        let np = parse_issue_or_pr_update(
            &pr,
            "AngelGab3/Kandly",
            "2026-12-30T17:00:00Z",
            &mut state,
            false,
            false,
        )
        .expect("pr");
        assert_eq!(np.subtitle, "PR #42");
        assert_eq!(np.body, "alice abrió: Add dark mode toggle");
        assert_eq!(np.speak, "alice abrió un pull request en Kandly: Add dark mode toggle.");

        let issue = json!({
            "number": 7,
            "title": "Button alignment bug",
            "state": "open",
            "created_at": "2026-12-30T18:05:00Z",
            "updated_at": "2026-12-30T18:05:00Z",
            "html_url": "https://github.com/AngelGab3/piano-studio/issues/7",
            "user": { "login": "AngelGab3" }
        });
        let ni = parse_issue_or_pr_update(
            &issue,
            "AngelGab3/piano-studio",
            "2026-12-30T17:00:00Z",
            &mut state,
            false,
            false,
        )
        .expect("issue");
        assert_eq!(ni.subtitle, "Issue #7");
        assert!(ni.is_self && ni.speak.is_empty());

        let cm = json!({
            "id": 999,
            "body": "Looks good to me!\nMore lines",
            "created_at": "2026-12-30T18:10:00Z",
            "updated_at": "2026-12-30T18:10:00Z",
            "html_url": "https://github.com/AngelGab3/piano-studio/issues/7#issuecomment-999",
            "user": { "login": "dave" }
        });
        let nc = parse_issue_comment(
            &cm,
            "AngelGab3/piano-studio",
            "2026-12-30T17:00:00Z",
            &mut state,
            false,
            false,
        )
        .expect("comment");
        assert_eq!(nc.subtitle, "Nuevo comentario");
        assert_eq!(nc.body, "dave: Looks good to me!");
        assert_eq!(nc.speak, "dave comentó en piano-studio.");
    }
}
