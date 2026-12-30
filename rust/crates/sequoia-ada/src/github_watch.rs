//! Lightweight ETag-gated GitHub repository update watcher for Ada.
//!
//! Monitors owned and collaborator repositories for the authenticated `gh` user
//! (default `AngelGab3`). Emits NDJSON `notify` events to `Ada.app` for:
//!   - `PushEvent`
//!   - `PullRequestEvent` (`opened`, `reopened`, `synchronize`, merged `closed`)
//!   - `IssuesEvent` (`opened`, `reopened`, `closed`)
//!   - `IssueCommentEvent` / `PullRequestReviewCommentEvent` (`created`)
//!
//! Self-updates produce silent clickable macOS banners; collaborator updates
//! also request spoken delivery from Ada unless focus/Pomodoro mode is active.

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

/// Convert a single GitHub Repository Event JSON object into a notification, if relevant.
pub fn parse_github_event(
    event: &Value,
    full_name: &str,
    user_login: &str,
    focus_active: bool,
    assistant_busy: bool,
) -> Option<GitHubNotification> {
    let id = event.get("id").and_then(|v| v.as_str()).unwrap_or("").trim();
    if id.is_empty() {
        return None;
    }
    let ev_type = event.get("type").and_then(|v| v.as_str()).unwrap_or("");
    let actor = event
        .get("actor")
        .and_then(|v| v.get("login"))
        .and_then(|v| v.as_str())
        .unwrap_or("Alguien")
        .trim();
    let payload = event.get("payload").unwrap_or(&Value::Null);
    let repo_short = repo_short_name(full_name);
    let is_self = !user_login.is_empty() && actor.eq_ignore_ascii_case(user_login);
    let can_speak = !is_self && !focus_active && !assistant_busy;

    let (subtitle, body, url, spoken_raw) = match ev_type {
        "PushEvent" => {
            let branch = payload
                .get("ref")
                .and_then(|v| v.as_str())
                .unwrap_or("main")
                .strip_prefix("refs/heads/")
                .unwrap_or_else(|| payload.get("ref").and_then(|v| v.as_str()).unwrap_or("main"));
            let commits = payload.get("commits").and_then(|v| v.as_array());
            let commit_count = payload
                .get("size")
                .and_then(|v| v.as_u64())
                .or_else(|| commits.map(|c| c.len() as u64))
                .unwrap_or(1)
                .max(1);
            let headline = commits
                .and_then(|arr| arr.first())
                .and_then(|c| c.get("message"))
                .and_then(|v| v.as_str())
                .map(|m| truncate_chars(m, 70))
                .unwrap_or_default();
            let head = payload.get("head").and_then(|v| v.as_str()).unwrap_or("");
            let url = if !head.is_empty() {
                format!("https://github.com/{}/commit/{}", full_name, head)
            } else {
                format!("https://github.com/{}/commits/{}", full_name, branch)
            };
            let body = if !headline.is_empty() {
                format!("{}: {}", actor, headline)
            } else if commit_count == 1 {
                format!("{} subió 1 commit a {}", actor, branch)
            } else {
                format!("{} subió {} commits a {}", actor, commit_count, branch)
            };
            let spoken = format!("{} actualizó {} en la rama {}.", actor, repo_short, branch);
            (format!("Push en {}", branch), body, url, spoken)
        }
        "PullRequestEvent" => {
            let action = payload.get("action").and_then(|v| v.as_str()).unwrap_or("");
            let pr = payload.get("pull_request").unwrap_or(&Value::Null);
            let merged = pr.get("merged").and_then(|v| v.as_bool()).unwrap_or(false);
            let verb = match action {
                "opened" => "abrió",
                "reopened" => "reabrió",
                "synchronize" => "actualizó",
                "closed" if merged => "mergeó",
                _ => return None,
            };
            let num = pr
                .get("number")
                .or_else(|| payload.get("number"))
                .and_then(|v| v.as_u64())
                .unwrap_or(0);
            let title = truncate_chars(
                pr.get("title").and_then(|v| v.as_str()).unwrap_or("Pull request"),
                70,
            );
            let url = pr
                .get("html_url")
                .and_then(|v| v.as_str())
                .filter(|s| !s.is_empty())
                .map(|s| s.to_string())
                .unwrap_or_else(|| format!("https://github.com/{}/pulls", full_name));
            let subtitle = if num > 0 {
                format!("PR #{}", num)
            } else {
                "Pull Request".to_string()
            };
            let body = format!("{} {}: {}", actor, verb, title);
            let spoken = format!(
                "{} {} un pull request en {}: {}.",
                actor, verb, repo_short, title
            );
            (subtitle, body, url, spoken)
        }
        "IssuesEvent" => {
            let action = payload.get("action").and_then(|v| v.as_str()).unwrap_or("");
            let verb = match action {
                "opened" => "abrió",
                "reopened" => "reabrió",
                "closed" => "cerró",
                _ => return None,
            };
            let issue = payload.get("issue").unwrap_or(&Value::Null);
            let num = issue.get("number").and_then(|v| v.as_u64()).unwrap_or(0);
            let title = truncate_chars(
                issue.get("title").and_then(|v| v.as_str()).unwrap_or("Issue"),
                70,
            );
            let url = issue
                .get("html_url")
                .and_then(|v| v.as_str())
                .filter(|s| !s.is_empty())
                .map(|s| s.to_string())
                .unwrap_or_else(|| format!("https://github.com/{}/issues", full_name));
            let subtitle = if num > 0 {
                format!("Issue #{}", num)
            } else {
                "Issue".to_string()
            };
            let body = format!("{} {}: {}", actor, verb, title);
            let spoken = format!("{} {} un issue en {}: {}.", actor, verb, repo_short, title);
            (subtitle, body, url, spoken)
        }
        "IssueCommentEvent" | "PullRequestReviewCommentEvent" => {
            let action = payload.get("action").and_then(|v| v.as_str()).unwrap_or("");
            if action != "created" {
                return None;
            }
            let comment = payload.get("comment").unwrap_or(&Value::Null);
            let snippet = truncate_chars(
                comment.get("body").and_then(|v| v.as_str()).unwrap_or(""),
                75,
            );
            let url = comment
                .get("html_url")
                .or_else(|| payload.get("issue").and_then(|i| i.get("html_url")))
                .or_else(|| payload.get("pull_request").and_then(|p| p.get("html_url")))
                .and_then(|v| v.as_str())
                .filter(|s| !s.is_empty())
                .map(|s| s.to_string())
                .unwrap_or_else(|| format!("https://github.com/{}", full_name));
            let body = if snippet.is_empty() {
                format!("{} dejó un comentario", actor)
            } else {
                format!("{}: {}", actor, snippet)
            };
            let spoken = format!("{} comentó en {}.", actor, repo_short);
            ("Nuevo comentario".to_string(), body, url, spoken)
        }
        _ => return None,
    };

    Some(GitHubNotification {
        id: id.to_string(),
        title: format!("GitHub · {}", repo_short),
        subtitle,
        body,
        url,
        speak: if can_speak { spoken_raw } else { String::new() },
        is_self,
    })
}

/// Process a batch of events (newest-first from GitHub API) against `state`,
/// deduplicating by `seen_event_ids` and returning notifications oldest-to-newest.
pub fn collect_new_notifications(
    events: &[Value],
    full_name: &str,
    state: &mut GitHubWatchState,
    focus_active: bool,
    assistant_busy: bool,
) -> Vec<GitHubNotification> {
    let seen: HashSet<String> = state.seen_event_ids.iter().cloned().collect();
    let user_login = state.user.clone();
    let mut out = Vec::new();
    for ev in events.iter().rev() {
        let id = ev.get("id").and_then(|v| v.as_str()).unwrap_or("").trim();
        if id.is_empty() || seen.contains(id) {
            continue;
        }
        record_seen_id(state, id);
        if let Some(note) = parse_github_event(ev, full_name, &user_login, focus_active, assistant_busy) {
            out.push(note);
        }
    }
    out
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
    let poll_secs = cfg.github_poll_seconds.clamp(30, 300);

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
            "{}/user/repos?affiliation=owner,collaborator&sort=updated&direction=desc&per_page=30",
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
                    let mut changed: Vec<(String, String, String)> = Vec::new();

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

                        if is_baseline {
                            state.repos.insert(
                                full_name,
                                RepoWatchEntry {
                                    pushed_at,
                                    updated_at,
                                    events_etag: String::new(),
                                },
                            );
                        } else {
                            let prev = state.repos.get(&full_name);
                            let did_change = match prev {
                                None => true,
                                Some(p) => p.pushed_at != pushed_at || p.updated_at != updated_at,
                            };
                            if did_change {
                                changed.push((full_name, pushed_at, updated_at));
                            }
                        }
                    }

                    if is_baseline {
                        save_state(&state_path, &state);
                    } else if !changed.is_empty() {
                        let focus_active = is_focus_mode_active(&focus_path);
                        let assistant_busy = busy.load(Ordering::Relaxed);
                        let mut dirty = true;

                        for (full_name, pushed_at, updated_at) in
                            changed.into_iter().take(MAX_CHANGED_REPOS_PER_CYCLE)
                        {
                            if stop.load(Ordering::Relaxed) {
                                break;
                            }
                            let prev_etag = state
                                .repos
                                .get(&full_name)
                                .map(|r| r.events_etag.clone())
                                .unwrap_or_default();
                            let ev_url = format!(
                                "{}/repos/{}/events?per_page=10",
                                GITHUB_API_BASE, full_name
                            );
                            match github_get_json(&agent, &ev_url, &cur_token, &prev_etag) {
                                FetchOutcome::Unauthorized => {
                                    token = None;
                                    break;
                                }
                                FetchOutcome::NotModified => {
                                    state.repos.insert(
                                        full_name,
                                        RepoWatchEntry {
                                            pushed_at,
                                            updated_at,
                                            events_etag: prev_etag,
                                        },
                                    );
                                    dirty = true;
                                }
                                FetchOutcome::Ok { etag: ev_etag, body: ev_body } => {
                                    if let Some(ev_arr) = ev_body.as_array() {
                                        let notes = collect_new_notifications(
                                            ev_arr,
                                            &full_name,
                                            &mut state,
                                            focus_active,
                                            assistant_busy,
                                        );
                                        for note in notes {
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
                                    }
                                    let entry_etag = if ev_etag.is_empty() { prev_etag } else { ev_etag };
                                    state.repos.insert(
                                        full_name,
                                        RepoWatchEntry {
                                            pushed_at,
                                            updated_at,
                                            events_etag: entry_etag,
                                        },
                                    );
                                    dirty = true;
                                }
                                FetchOutcome::Error => {}
                            }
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
    fn test_parse_github_events_and_speak_policy() {
        let push_self = json!({
            "id": "101",
            "type": "PushEvent",
            "actor": { "login": "AngelGab3" },
            "payload": {
                "ref": "refs/heads/main",
                "head": "abc1234",
                "size": 1,
                "commits": [{ "message": "fix: improve Ada TTS latency\nmore details" }]
            }
        });
        let n1 = parse_github_event(&push_self, "AngelGab3/macos-dotfiles", "AngelGab3", false, false)
            .expect("push self");
        assert_eq!(n1.title, "GitHub · macos-dotfiles");
        assert_eq!(n1.subtitle, "Push en main");
        assert_eq!(n1.body, "AngelGab3: fix: improve Ada TTS latency");
        assert_eq!(n1.url, "https://github.com/AngelGab3/macos-dotfiles/commit/abc1234");
        assert!(n1.is_self);
        assert!(n1.speak.is_empty(), "self update must be silent");

        let push_collab = json!({
            "id": "102",
            "type": "PushEvent",
            "actor": { "login": "octocat" },
            "payload": {
                "ref": "refs/heads/feat/ui",
                "head": "def5678",
                "size": 2,
                "commits": []
            }
        });
        let n2 = parse_github_event(&push_collab, "AngelGab3/Kandly", "AngelGab3", false, false)
            .expect("push collab");
        assert!(!n2.is_self);
        assert_eq!(n2.body, "octocat subió 2 commits a feat/ui");
        assert_eq!(n2.speak, "octocat actualizó Kandly en la rama feat/ui.");

        let n2_focus = parse_github_event(&push_collab, "AngelGab3/Kandly", "AngelGab3", true, false)
            .expect("push collab focus");
        assert!(n2_focus.speak.is_empty(), "focus mode must silence Ada voice");

        let pr_opened = json!({
            "id": "103",
            "type": "PullRequestEvent",
            "actor": { "login": "alice" },
            "payload": {
                "action": "opened",
                "number": 42,
                "pull_request": {
                    "number": 42,
                    "title": "Add dark mode toggle",
                    "html_url": "https://github.com/AngelGab3/Kandly/pull/42",
                    "merged": false
                }
            }
        });
        let n3 = parse_github_event(&pr_opened, "AngelGab3/Kandly", "AngelGab3", false, false)
            .expect("pr opened");
        assert_eq!(n3.subtitle, "PR #42");
        assert_eq!(n3.body, "alice abrió: Add dark mode toggle");
        assert_eq!(n3.url, "https://github.com/AngelGab3/Kandly/pull/42");
        assert_eq!(n3.speak, "alice abrió un pull request en Kandly: Add dark mode toggle.");

        let pr_merged = json!({
            "id": "104",
            "type": "PullRequestEvent",
            "actor": { "login": "bob" },
            "payload": {
                "action": "closed",
                "pull_request": {
                    "number": 43,
                    "title": "Speed up build",
                    "html_url": "https://github.com/AngelGab3/Kandly/pull/43",
                    "merged": true
                }
            }
        });
        let n4 = parse_github_event(&pr_merged, "AngelGab3/Kandly", "AngelGab3", false, false)
            .expect("pr merged");
        assert_eq!(n4.body, "bob mergeó: Speed up build");

        let issue_opened = json!({
            "id": "105",
            "type": "IssuesEvent",
            "actor": { "login": "carol" },
            "payload": {
                "action": "opened",
                "issue": {
                    "number": 7,
                    "title": "Button alignment bug",
                    "html_url": "https://github.com/AngelGab3/piano-studio/issues/7"
                }
            }
        });
        let n5 = parse_github_event(&issue_opened, "AngelGab3/piano-studio", "AngelGab3", false, false)
            .expect("issue opened");
        assert_eq!(n5.subtitle, "Issue #7");
        assert_eq!(n5.body, "carol abrió: Button alignment bug");
        assert_eq!(n5.url, "https://github.com/AngelGab3/piano-studio/issues/7");

        let comment = json!({
            "id": "106",
            "type": "IssueCommentEvent",
            "actor": { "login": "dave" },
            "payload": {
                "action": "created",
                "comment": {
                    "body": "Looks good to me!\nSecond line ignored",
                    "html_url": "https://github.com/AngelGab3/piano-studio/issues/7#issuecomment-1"
                }
            }
        });
        let n6 = parse_github_event(&comment, "AngelGab3/piano-studio", "AngelGab3", false, false)
            .expect("comment");
        assert_eq!(n6.subtitle, "Nuevo comentario");
        assert_eq!(n6.body, "dave: Looks good to me!");
        assert_eq!(n6.speak, "dave comentó en piano-studio.");

        for ignored_type in ["WatchEvent", "ForkEvent", "ReleaseEvent"] {
            let ev = json!({
                "id": format!("ign-{}", ignored_type),
                "type": ignored_type,
                "actor": { "login": "stranger" },
                "payload": {}
            });
            assert!(
                parse_github_event(&ev, "AngelGab3/Kandly", "AngelGab3", false, false).is_none(),
                "{} must be ignored",
                ignored_type
            );
        }
    }

    #[test]
    fn test_collect_deduplicates_seen_event_ids() {
        let mut state = GitHubWatchState {
            user: "AngelGab3".to_string(),
            ..Default::default()
        };
        let events = vec![
            json!({
                "id": "e2",
                "type": "PushEvent",
                "actor": { "login": "octocat" },
                "payload": { "ref": "refs/heads/main", "head": "222", "commits": [{ "message": "second" }] }
            }),
            json!({
                "id": "e1",
                "type": "PushEvent",
                "actor": { "login": "octocat" },
                "payload": { "ref": "refs/heads/main", "head": "111", "commits": [{ "message": "first" }] }
            }),
        ];
        let first = collect_new_notifications(&events, "AngelGab3/Kandly", &mut state, false, false);
        assert_eq!(first.len(), 2);
        // Oldest-to-newest order
        assert_eq!(first[0].id, "e1");
        assert_eq!(first[1].id, "e2");

        let second = collect_new_notifications(&events, "AngelGab3/Kandly", &mut state, false, false);
        assert!(second.is_empty(), "already seen events must not repeat");
    }
}
