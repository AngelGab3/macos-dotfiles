//! Persistent warm `agy --input-format stream-json` session and NDJSON worker loop
//! matching `Ada.app`'s `AdaRouterClient` protocol verbatim.

use crate::classify::{detect_level2, sanitize_for_speech, strip_wake_word};
use crate::exec::{
    build_active_contact_card, build_context_prefix_for_turn, clear_session, load_session,
    match_any_l0_intent, route_query, save_session, terminate_active_child, AdaConfig,
};
use crate::github_watch::github_watcher_loop;
use crate::memory::{memory_md_mtime, record_session_turn, trigger_async_consolidation};
use crate::whatsapp_watch::whatsapp_watcher_loop;
use sequoia_core::config::home_dir;
use sequoia_core::macos::enriched_path;
use serde_json::{json, Value};
use std::collections::HashSet;
use std::io::{self, BufRead, BufReader, Write};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

struct WarmProc {
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
    conversation_id: Option<String>,
    started_at: Instant,
    memory_sent: bool,
    last_memory_mtime: f64,
    last_working_seq: u64,
    injected_memory_ids: HashSet<i64>,
}

pub struct WarmAgySession {
    cfg: AdaConfig,
    session_path: PathBuf,
    inner: Mutex<Option<WarmProc>>,
    use_agent: Mutex<bool>,
}

impl WarmAgySession {
    pub fn new(cfg: AdaConfig, session_path: PathBuf) -> Self {
        Self {
            cfg,
            session_path,
            inner: Mutex::new(None),
            use_agent: Mutex::new(true),
        }
    }

    fn kill_proc(wp: &mut WarmProc) {
        let pid = wp.child.id() as i32;
        if let Ok(None) = wp.child.try_wait() {
            unsafe {
                libc::killpg(pid, libc::SIGTERM);
            }
            let deadline = Instant::now() + Duration::from_millis(1500);
            loop {
                match wp.child.try_wait() {
                    Ok(Some(_)) => break,
                    Ok(None) if Instant::now() < deadline => {
                        thread::sleep(Duration::from_millis(40));
                    }
                    _ => {
                        unsafe {
                            libc::killpg(pid, libc::SIGKILL);
                        }
                        let _ = wp.child.wait();
                        break;
                    }
                }
            }
        }
    }

    fn start_locked(&self, guard: &mut Option<WarmProc>) -> bool {
        let initial_agent = *self.use_agent.lock().unwrap();
        let attempts: Vec<bool> = if initial_agent {
            vec![true, false]
        } else {
            vec![false]
        };

        for attempt_agent in attempts {
            let mut cmd = Command::new(&self.cfg.agy_bin);
            cmd.args(["--model", &self.cfg.level1_model]);
            if self.cfg.skip_permissions {
                cmd.arg("--dangerously-skip-permissions");
            } else {
                cmd.args(["--mode", "auto"]);
            }
            cmd.args([
                "--input-format",
                "stream-json",
                "--output-format",
                "stream-json",
                "-p",
                "",
            ]);
            let agent_name = self.cfg.agent.trim();
            if attempt_agent && !agent_name.is_empty() {
                cmd.args(["--agent", agent_name]);
            }
            cmd.current_dir(home_dir())
                .env("PATH", enriched_path())
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::null());
            unsafe {
                cmd.pre_exec(|| {
                    libc::setsid();
                    Ok(())
                });
            }

            let mut child = match cmd.spawn() {
                Ok(c) => c,
                Err(_) => continue,
            };
            let stdin = match child.stdin.take() {
                Some(s) => s,
                None => {
                    let _ = child.kill();
                    let _ = child.wait();
                    continue;
                }
            };
            let stdout_raw = match child.stdout.take() {
                Some(s) => s,
                None => {
                    let _ = child.kill();
                    let _ = child.wait();
                    continue;
                }
            };
            let mut stdout = BufReader::new(stdout_raw);
            let mut init_line = String::new();
            let ok_init = matches!(stdout.read_line(&mut init_line), Ok(n) if n > 0);
            if ok_init {
                if let Ok(ev) = serde_json::from_str::<Value>(&init_line) {
                    if ev.get("event").and_then(|v| v.as_str()) == Some("init") {
                        let cid = ev
                            .get("conversation_id")
                            .and_then(|v| v.as_str())
                            .map(|s| s.to_string());
                        *self.use_agent.lock().unwrap() = attempt_agent;
                        *guard = Some(WarmProc {
                            child,
                            stdin,
                            stdout,
                            conversation_id: cid,
                            started_at: Instant::now(),
                            memory_sent: false,
                            last_memory_mtime: 0.0,
                            last_working_seq: 0,
                            injected_memory_ids: HashSet::new(),
                        });
                        return true;
                    }
                }
            }
            let mut tmp = WarmProc {
                child,
                stdin,
                stdout,
                conversation_id: None,
                started_at: Instant::now(),
                memory_sent: false,
                last_memory_mtime: 0.0,
                last_working_seq: 0,
                injected_memory_ids: HashSet::new(),
            };
            Self::kill_proc(&mut tmp);
        }
        false
    }

    pub fn ensure_started(&self) -> bool {
        let mut guard = self.inner.lock().unwrap();
        let ttl = self.cfg.session_ttl_seconds;
        let mut expired = false;
        let alive = if let Some(ref mut wp) = *guard {
            expired = ttl > 0 && wp.started_at.elapsed().as_secs_f64() > ttl as f64;
            !expired && matches!(wp.child.try_wait(), Ok(None))
        } else {
            false
        };
        if alive {
            return true;
        }
        if expired {
            trigger_async_consolidation(&self.cfg);
        }
        if let Some(mut old) = guard.take() {
            Self::kill_proc(&mut old);
        }
        self.start_locked(&mut guard)
    }

    pub fn shutdown(&self) {
        let mut guard = self.inner.lock().unwrap();
        if let Some(mut wp) = guard.take() {
            Self::kill_proc(&mut wp);
        }
    }

    pub fn current_conversation_id(&self) -> Option<String> {
        let guard = self.inner.lock().unwrap();
        guard.as_ref().and_then(|wp| wp.conversation_id.clone())
    }

    pub fn reset(self: &Arc<Self>) {
        trigger_async_consolidation(&self.cfg);
        clear_session(&self.session_path);
        self.shutdown();
        let cloned = Arc::clone(self);
        thread::spawn(move || {
            let _ = cloned.ensure_started();
        });
    }

    fn is_agent_executor_error(err: &str) -> bool {
        let low = err.to_lowercase();
        low.contains("failed to construct executor")
            || low.contains("not found in registry")
            || low.contains("unknown component")
            || low.contains("agent")
    }

    fn ask_once<FDelta, FStatus>(
        &self,
        prompt: &str,
        on_delta: &FDelta,
        on_status: &FStatus,
    ) -> (bool, String, Option<String>, String)
    where
        FDelta: Fn(&str),
        FStatus: Fn(&str),
    {
        if !self.ensure_started() {
            return (
                false,
                String::new(),
                None,
                "No pude iniciar la sesión persistente de Antigravity.".to_string(),
            );
        }

        let mut guard = self.inner.lock().unwrap();
        let wp = match guard.as_mut() {
            Some(w) => w,
            None => {
                return (
                    false,
                    String::new(),
                    None,
                    "La sesión de Antigravity no está disponible.".to_string(),
                );
            }
        };

        let cur_mem_mt = memory_md_mtime(&self.cfg);
        let need_full_memory = !wp.memory_sent || (cur_mem_mt - wp.last_memory_mtime).abs() > 1e-6;
        if need_full_memory {
            wp.injected_memory_ids.clear();
        }
        let (ctx, latest_seq) = build_context_prefix_for_turn(
            &self.cfg,
            prompt,
            need_full_memory,
            &mut wp.injected_memory_ids,
            wp.last_working_seq,
        );
        let payload = json!({
            "event": "user",
            "message": { "content": format!("[ADA_VOICE] {}{}", ctx, prompt) }
        });
        let line_out = format!("{}\n", payload);
        if let Err(e) = wp.stdin.write_all(line_out.as_bytes()).and_then(|_| wp.stdin.flush()) {
            let mut dead = guard.take().unwrap();
            Self::kill_proc(&mut dead);
            return (
                false,
                String::new(),
                None,
                format!("Error escribiendo a Antigravity: {}", e),
            );
        }
        wp.memory_sent = true;
        wp.last_memory_mtime = cur_mem_mt;
        wp.last_working_seq = latest_seq;

        let timeout_secs = self.cfg.level1_timeout_seconds.max(10);
        let kill_pid = wp.child.id() as i32;
        let done_flag = Arc::new(AtomicBool::new(false));
        let done_clone = Arc::clone(&done_flag);
        thread::spawn(move || {
            let mut waited = 0u64;
            while waited < timeout_secs * 1000 && !done_clone.load(Ordering::Relaxed) {
                thread::sleep(Duration::from_millis(200));
                waited += 200;
            }
            if !done_clone.load(Ordering::Relaxed) {
                unsafe {
                    libc::killpg(kill_pid, libc::SIGTERM);
                }
            }
        });

        let mut accumulated = String::new();
        let mut conv_id = wp.conversation_id.clone();
        let mut line = String::new();

        let result = loop {
            line.clear();
            match wp.stdout.read_line(&mut line) {
                Ok(0) | Err(_) => {
                    break (
                        false,
                        String::new(),
                        conv_id,
                        "La sesión persistente se cerró inesperadamente.".to_string(),
                    );
                }
                Ok(_) => {
                    let trimmed = line.trim();
                    if trimmed.is_empty() {
                        continue;
                    }
                    let ev: Value = match serde_json::from_str::<Value>(trimmed) {
                        Ok(v) if v.is_object() => v,
                        _ => continue,
                    };
                    match ev.get("event").and_then(|v| v.as_str()).unwrap_or("") {
                        "step_update" => {
                            if let Some(su) = ev.get("step_update") {
                                let st = su.get("step_type").and_then(|v| v.as_str()).unwrap_or("");
                                let state = su.get("state").and_then(|v| v.as_str()).unwrap_or("");
                                if st == "agent_response" {
                                    if let Some(delta) = su.get("text_delta").and_then(|v| v.as_str()) {
                                        if !delta.is_empty() {
                                            accumulated.push_str(delta);
                                            on_delta(&accumulated);
                                        }
                                    }
                                } else if !st.is_empty() && st != "user_input" && state == "ACTIVE" {
                                    on_status(&format!("Ejecutando {}…", st));
                                }
                            }
                        }
                        "result" => {
                            let res = ev.get("result").cloned().unwrap_or_else(|| json!({}));
                            let status = res
                                .get("status")
                                .and_then(|v| v.as_str())
                                .unwrap_or("")
                                .to_uppercase();
                            if let Some(new_cid) = res.get("conversation_id").and_then(|v| v.as_str()) {
                                conv_id = Some(new_cid.to_string());
                                wp.conversation_id = conv_id.clone();
                            }
                            wp.started_at = Instant::now();
                            let err_str = res
                                .get("error")
                                .and_then(|v| v.as_str())
                                .unwrap_or("")
                                .to_string();
                            if status == "ERROR" || !err_str.is_empty() {
                                break (
                                    false,
                                    String::new(),
                                    conv_id,
                                    if err_str.is_empty() {
                                        "Error de Antigravity.".to_string()
                                    } else {
                                        err_str
                                    },
                                );
                            }
                            let resp_text = res
                                .get("response")
                                .and_then(|v| v.as_str())
                                .map(|s| s.trim().to_string())
                                .filter(|s| !s.is_empty())
                                .unwrap_or_else(|| accumulated.trim().to_string());
                            record_session_turn(&self.cfg, "user", prompt);
                            record_session_turn(&self.cfg, "assistant", &resp_text);
                            if let Some(ref cid) = conv_id {
                                save_session(
                                    json!({
                                        "conversation_id": cid,
                                        "last_tier": 1,
                                        "last_model": self.cfg.level1_model,
                                        "last_prompt": prompt,
                                    }),
                                    &self.session_path,
                                );
                            }
                            break (true, resp_text, conv_id, String::new());
                        }
                        _ => {}
                    }
                }
            }
        };

        done_flag.store(true, Ordering::Relaxed);
        if !result.0
            && (result.3.contains("inesperadamente") || Self::is_agent_executor_error(&result.3))
        {
            if let Some(mut dead) = guard.take() {
                Self::kill_proc(&mut dead);
            }
        }
        result
    }

    pub fn ask<FDelta, FStatus>(
        &self,
        prompt: &str,
        on_delta: FDelta,
        on_status: FStatus,
    ) -> (bool, String, Option<String>, String)
    where
        FDelta: Fn(&str),
        FStatus: Fn(&str),
    {
        let res = self.ask_once(prompt, &on_delta, &on_status);
        if !res.0 && Self::is_agent_executor_error(&res.3) {
            let had_agent = {
                let mut ua = self.use_agent.lock().unwrap();
                let prev = *ua;
                *ua = false;
                prev
            };
            if had_agent {
                self.shutdown();
                return self.ask_once(prompt, &on_delta, &on_status);
            }
        }
        res
    }
}

pub fn run_worker_loop(cfg: AdaConfig, session_path: &Path) -> i32 {
    let warm = Arc::new(WarmAgySession::new(cfg.clone(), session_path.to_path_buf()));
    let stop = Arc::new(AtomicBool::new(false));
    let busy = Arc::new(AtomicBool::new(false));
    let out_lock = Arc::new(Mutex::new(()));

    let _ = signal_hook::flag::register(signal_hook::consts::SIGTERM, Arc::clone(&stop));
    let _ = signal_hook::flag::register(signal_hook::consts::SIGINT, Arc::clone(&stop));

    let emit = |obj: Value| {
        let _g = out_lock.lock().unwrap();
        let mut stdout = io::stdout().lock();
        if let Ok(line) = serde_json::to_string(&obj) {
            let _ = writeln!(stdout, "{}", line);
            let _ = stdout.flush();
        }
    };

    // Pre-warm agy in background
    let warm_bg = Arc::clone(&warm);
    thread::spawn(move || {
        let _ = warm_bg.ensure_started();
    });

    // Lightweight mtime-gated WhatsApp favorites watcher (no extra daemon process)
    let stop_wa = Arc::clone(&stop);
    let busy_wa = Arc::clone(&busy);
    let cfg_wa = cfg.clone();
    thread::spawn(move || {
        whatsapp_watcher_loop(stop_wa, busy_wa, cfg_wa);
    });

    // Lightweight ETag-gated GitHub repository update watcher
    let stop_gh = Arc::clone(&stop);
    let busy_gh = Arc::clone(&busy);
    let cfg_gh = cfg.clone();
    let out_lock_gh = Arc::clone(&out_lock);
    thread::spawn(move || {
        github_watcher_loop(stop_gh, busy_gh, cfg_gh, move |obj| {
            let _g = out_lock_gh.lock().unwrap();
            let mut stdout = io::stdout().lock();
            if let Ok(line) = serde_json::to_string(&obj) {
                let _ = writeln!(stdout, "{}", line);
                let _ = stdout.flush();
            }
        });
    });

    emit(json!({"event": "ready"}));

    let stdin = io::stdin();
    for line_res in stdin.lock().lines() {
        if stop.load(Ordering::Relaxed) {
            break;
        }
        let line = match line_res {
            Ok(l) => l,
            Err(_) => break,
        };
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let req: Value = match serde_json::from_str::<Value>(trimmed) {
            Ok(v) if v.is_object() => v,
            _ => continue,
        };

        let req_id = req.get("id").cloned().unwrap_or(Value::Null);
        let ev_type = req.get("event").and_then(|v| v.as_str()).unwrap_or("");
        if ev_type == "ping" {
            emit(json!({
                "id": req_id,
                "event": "pong",
                "conversation_id": warm.current_conversation_id(),
            }));
            continue;
        }
        if ev_type == "reset" {
            warm.reset();
            emit(json!({
                "id": req_id,
                "event": "result",
                "ok": true,
                "tier": 0,
                "model": "local",
                "action": "session_reset",
                "conversation_id": Value::Null,
                "display_text": "Conversación reiniciada.",
                "spoken_text": "Conversación reiniciada.",
                "elapsed_seconds": 0.0,
            }));
            continue;
        }

        let raw_query = req.get("query").and_then(|v| v.as_str()).unwrap_or("");
        let mut force_deep = req.get("deep").and_then(|v| v.as_bool()).unwrap_or(false);
        let escalate_last = req.get("escalate").and_then(|v| v.as_bool()).unwrap_or(false);
        let new_session = req.get("new_session").and_then(|v| v.as_bool()).unwrap_or(false);

        let t0 = Instant::now();
        let mut cleaned = strip_wake_word(raw_query);

        if new_session && cleaned.is_empty() && !escalate_last {
            warm.reset();
            emit(json!({
                "id": req_id,
                "event": "result",
                "ok": true,
                "tier": 0,
                "model": "local",
                "action": "session_reset",
                "conversation_id": Value::Null,
                "display_text": "Conversación reiniciada.",
                "spoken_text": "Conversación reiniciada.",
                "elapsed_seconds": (t0.elapsed().as_secs_f64() * 1000.0).round() / 1000.0,
            }));
            continue;
        }

        if new_session {
            warm.reset();
        }

        if escalate_last {
            force_deep = true;
            if cleaned.is_empty() {
                let sess = load_session(session_path, cfg.session_ttl_seconds);
                let last_p = sess
                    .get("last_prompt")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .trim();
                cleaned = if !last_p.is_empty() {
                    format!("Profundiza y verifica con máximo detalle mi petición anterior: {}", last_p)
                } else {
                    "Profundiza en nuestra conversación actual con mayor detalle.".to_string()
                };
            }
        }

        if cleaned.is_empty() {
            emit(json!({
                "id": req_id,
                "event": "result",
                "ok": false,
                "tier": 0,
                "model": "local",
                "conversation_id": warm.current_conversation_id(),
                "display_text": "No escuché ninguna instrucción.",
                "spoken_text": "No escuché ninguna instrucción.",
                "elapsed_seconds": (t0.elapsed().as_secs_f64() * 1000.0).round() / 1000.0,
            }));
            continue;
        }

        let (is_deep, _) = detect_level2(&cleaned, force_deep);
        busy.store(true, Ordering::Relaxed);
        if !is_deep {
            if let Some(l0_intent) = match_any_l0_intent(&cleaned, &cfg) {
                if l0_intent.action == "session_reset" {
                    warm.reset();
                    emit(json!({
                        "id": req_id,
                        "event": "result",
                        "ok": true,
                        "tier": 0,
                        "model": "local",
                        "action": "session_reset",
                        "conversation_id": Value::Null,
                        "display_text": "Listo, empezamos una conversación nueva.",
                        "spoken_text": "Listo, empezamos una conversación nueva.",
                        "elapsed_seconds": (t0.elapsed().as_secs_f64() * 1000.0).round() / 1000.0,
                    }));
                    busy.store(false, Ordering::Relaxed);
                    continue;
                }
                let mut res = route_query(&cleaned, false, None, false, false, &cfg, session_path);
                if let Some(obj) = res.as_object_mut() {
                    obj.insert("id".to_string(), req_id);
                    obj.insert("event".to_string(), json!("result"));
                }
                emit(res);
                busy.store(false, Ordering::Relaxed);
                continue;
            }

            let rid_d = req_id.clone();
            let rid_s = req_id.clone();
            let (ok, resp_text, conv_id, err) = warm.ask(
                &cleaned,
                |txt| emit(json!({"id": rid_d, "event": "delta", "text": txt})),
                |msg| emit(json!({"id": rid_s, "event": "status", "text": msg})),
            );
            if ok {
                let display_text = if resp_text.is_empty() {
                    "Listo.".to_string()
                } else {
                    resp_text
                };
                let spoken_text = sanitize_for_speech(&display_text, cfg.max_spoken_chars);
                emit(json!({
                    "id": req_id,
                    "event": "result",
                    "ok": true,
                    "tier": 1,
                    "model": cfg.level1_model,
                    "conversation_id": conv_id,
                    "display_text": display_text,
                    "spoken_text": spoken_text,
                    "contact_card": build_active_contact_card(&cfg).unwrap_or(Value::Null),
                    "elapsed_seconds": (t0.elapsed().as_secs_f64() * 1000.0).round() / 1000.0,
                }));
                busy.store(false, Ordering::Relaxed);
                continue;
            }

            let mut fb = route_query(&cleaned, false, Some(1), false, false, &cfg, session_path);
            if let Some(obj) = fb.as_object_mut() {
                if !obj.get("ok").and_then(|v| v.as_bool()).unwrap_or(false) && !err.is_empty() {
                    obj.insert("error".to_string(), json!(err));
                }
                obj.insert("id".to_string(), req_id);
                obj.insert("event".to_string(), json!("result"));
            }
            emit(fb);
            busy.store(false, Ordering::Relaxed);
            continue;
        }

        let mut res = route_query(&cleaned, true, None, false, escalate_last, &cfg, session_path);
        if let Some(obj) = res.as_object_mut() {
            obj.insert("id".to_string(), req_id);
            obj.insert("event".to_string(), json!("result"));
        }
        emit(res);
        busy.store(false, Ordering::Relaxed);
    }

    stop.store(true, Ordering::Relaxed);
    warm.shutdown();
    terminate_active_child();
    0
}
