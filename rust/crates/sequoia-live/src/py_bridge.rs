use crate::c_engine::VisualOutput;
use crate::theme::{
    fg, render_unicode_table, ACCENT_AHEAD, ACCENT_CLEAN, ACCENT_DIRTY, ACCENT_ERR, BOLD,
    FG_FAINT, FG_MUTED, FG_PRIMARY, FG_SECONDARY, RESET,
};
use regex::Regex;
use sequoia_core::config::scripts_dir;
use sequoia_core::macos::enriched_path;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::LazyLock;

static TF_IMPORT_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)^\s*(import\s+(tensorflow|keras)|from\s+(tensorflow|keras)\b)").unwrap());

pub fn needs_tf(code: &str) -> bool {
    TF_IMPORT_RE.is_match(code)
}

fn python_for_env(use_tf: bool) -> (String, &'static str) {
    if use_tf {
        let tf_py = "/opt/miniconda3/envs/tf-metal/bin/python";
        if Path::new(tf_py).is_file() {
            return (tf_py.to_string(), "tf-metal");
        }
    }
    let ds_py = "/opt/miniconda3/envs/Data_Science/bin/python";
    if Path::new(ds_py).is_file() {
        return (ds_py.to_string(), "Data_Science");
    }
    let conda_py = "/opt/miniconda3/bin/python3";
    if Path::new(conda_py).is_file() {
        return (conda_py.to_string(), "conda");
    }
    ("python3".to_string(), "python3")
}

pub struct PyWorkerManager {
    child: Option<Child>,
    stdin: Option<ChildStdin>,
    stdout: Option<BufReader<ChildStdout>>,
    active_env: Option<&'static str>,
    next_id: u64,
}

impl Default for PyWorkerManager {
    fn default() -> Self {
        Self::new()
    }
}

impl PyWorkerManager {
    pub fn new() -> Self {
        Self {
            child: None,
            stdin: None,
            stdout: None,
            active_env: None,
            next_id: 1,
        }
    }

    #[allow(dead_code)]
    pub fn active_env(&self) -> Option<&'static str> {
        self.active_env
    }

    pub fn stop(&mut self) {
        if let Some(mut sin) = self.stdin.take() {
            let _ = writeln!(sin, "{{\"cmd\":\"quit\"}}");
            let _ = sin.flush();
        }
        self.stdout = None;
        if let Some(mut ch) = self.child.take() {
            let _ = ch.kill();
            let _ = ch.wait();
        }
        self.active_env = None;
    }

    fn ensure_started(&mut self, use_tf: bool) -> Result<&'static str, String> {
        let (py_bin, env_name) = python_for_env(use_tf);
        let alive = self
            .child
            .as_mut()
            .map(|c| c.try_wait().ok().flatten().is_none())
            .unwrap_or(false);
        if alive && self.active_env == Some(env_name) {
            return Ok(env_name);
        }
        self.stop();

        let worker = scripts_dir().join("live").join("py_worker.py");
        if !worker.is_file() {
            return Err(format!("No se encontró {}", worker.display()));
        }
        let mut child = Command::new(&py_bin)
            .env("PATH", enriched_path())
            .env("PYTHONUNBUFFERED", "1")
            .env("MPLBACKEND", "Agg")
            .arg(&worker)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("Error iniciando {}: {}", py_bin, e))?;

        let stdin = child.stdin.take().ok_or("Sin stdin en worker")?;
        let stdout = child.stdout.take().ok_or("Sin stdout en worker")?;
        self.child = Some(child);
        self.stdin = Some(stdin);
        self.stdout = Some(BufReader::new(stdout));
        self.active_env = Some(env_name);
        Ok(env_name)
    }

    pub fn reset(&mut self) -> bool {
        if self.child.is_none() {
            return true;
        }
        let req_id = self.next_id;
        self.next_id += 1;
        if let Some(ref mut sin) = self.stdin {
            if writeln!(sin, "{}", json!({"id": req_id, "cmd": "reset"})).is_ok() {
                let _ = sin.flush();
                if let Some(ref mut sout) = self.stdout {
                    let mut line = String::new();
                    if sout.read_line(&mut line).is_ok() {
                        return true;
                    }
                }
            }
        }
        self.stop();
        true
    }

    pub fn exec_code<F>(
        &mut self,
        code: &str,
        filename: &str,
        cwd: Option<&Path>,
        width: usize,
        mut on_progress: F,
    ) -> VisualOutput
    where
        F: FnMut(Vec<(String, PathBuf)>),
    {
        // Keep tf-metal active if already started so follow-up cells keep TF model in RAM.
        let use_tf = needs_tf(code) || self.active_env == Some("tf-metal");
        let env_name = match self.ensure_started(use_tf) {
            Ok(n) => n,
            Err(e) => {
                return VisualOutput {
                    lines: vec![format!("{}{}{}", fg(ACCENT_ERR), e, RESET)],
                    ok: false,
                    subtitle: "error".into(),
                    ..Default::default()
                };
            }
        };

        let req_id = self.next_id;
        self.next_id += 1;
        let payload = json!({
            "id": req_id,
            "cmd": "exec",
            "code": code,
            "filename": filename,
            "cwd": cwd.map(|p| p.to_string_lossy().into_owned()),
        });

        let send_ok = if let Some(ref mut sin) = self.stdin {
            writeln!(sin, "{}", payload).is_ok() && sin.flush().is_ok()
        } else {
            false
        };
        if !send_ok {
            self.stop();
            return VisualOutput {
                lines: vec![format!("{}Worker de Python cerrado inesperadamente.{}", fg(ACCENT_ERR), RESET)],
                ok: false,
                subtitle: env_name.into(),
                ..Default::default()
            };
        }

        let mut line = String::new();
        loop {
            line.clear();
            let n = match self.stdout.as_mut() {
                Some(r) => match r.read_line(&mut line) {
                    Ok(n) => n,
                    Err(_) => 0,
                },
                None => 0,
            };
            if n == 0 {
                self.stop();
                return VisualOutput {
                    lines: vec![format!("{}Conexión perdida con el worker Python.{}", fg(ACCENT_ERR), RESET)],
                    ok: false,
                    subtitle: env_name.into(),
                    ..Default::default()
                };
            }
            let Ok(msg) = serde_json::from_str::<Value>(&line) else {
                continue;
            };
            let mtype = msg.get("type").and_then(|v| v.as_str()).unwrap_or("");
            if mtype == "progress" {
                let mut pimgs = Vec::new();
                if let Some(arr) = msg.get("items").and_then(|v| v.as_array()) {
                    for it in arr {
                        if it.get("kind").and_then(|v| v.as_str()) == Some("image") {
                            if let Some(p) = it.get("path").and_then(|v| v.as_str()) {
                                let title = it
                                    .get("title")
                                    .and_then(|v| v.as_str())
                                    .unwrap_or("Entrenamiento")
                                    .to_string();
                                pimgs.push((title, PathBuf::from(p)));
                            }
                        }
                    }
                }
                if !pimgs.is_empty() {
                    on_progress(pimgs);
                }
                continue;
            }
            if mtype == "result" {
                return format_py_result(&msg, env_name, width.max(28));
            }
        }
    }
}

impl Drop for PyWorkerManager {
    fn drop(&mut self) {
        self.stop();
    }
}

fn format_py_result(msg: &Value, env_name: &str, width: usize) -> VisualOutput {
    let ok = msg.get("ok").and_then(|v| v.as_bool()).unwrap_or(false);
    let elapsed_ms = msg.get("elapsed_ms").and_then(|v| v.as_u64()).unwrap_or(0);
    let err = msg.get("error").and_then(|v| v.as_str()).unwrap_or("");
    let mut lines: Vec<String> = Vec::new();
    let mut images: Vec<(String, PathBuf)> = Vec::new();

    if !ok && !err.is_empty() {
        lines.push(format!("{}{}✗ Error de ejecución{}", BOLD, fg(ACCENT_ERR), RESET));
        for ln in err.lines() {
            lines.push(format!("{}{}{}", fg(ACCENT_ERR), ln, RESET));
        }
        lines.push(String::new());
    }

    if let Some(items) = msg.get("items").and_then(|v| v.as_array()) {
        for it in items {
            let kind = it.get("kind").and_then(|v| v.as_str()).unwrap_or("");
            let title = it.get("title").and_then(|v| v.as_str()).unwrap_or("");
            match kind {
                "image" => {
                    if let Some(p) = it.get("path").and_then(|v| v.as_str()) {
                        images.push((title.to_string(), PathBuf::from(p)));
                    }
                }
                "table" => {
                    lines.push(format!("{}{}◆ {}{}", BOLD, fg(ACCENT_AHEAD), title, RESET));
                    let headers: Vec<String> = it
                        .get("headers")
                        .and_then(|v| v.as_array())
                        .map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect())
                        .unwrap_or_default();
                    let types: Vec<String> = it
                        .get("types")
                        .and_then(|v| v.as_array())
                        .map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect())
                        .unwrap_or_default();
                    let rows: Vec<Vec<String>> = it
                        .get("rows")
                        .and_then(|v| v.as_array())
                        .map(|a| {
                            a.iter()
                                .map(|r| {
                                    r.as_array()
                                        .map(|cs| {
                                            cs.iter()
                                                .map(|c| c.as_str().unwrap_or("").to_string())
                                                .collect()
                                        })
                                        .unwrap_or_default()
                                })
                                .collect()
                        })
                        .unwrap_or_default();
                    let mut sparklines = HashMap::new();
                    if let Some(obj) = it.get("sparklines").and_then(|v| v.as_object()) {
                        for (k, v) in obj {
                            if let Some(s) = v.as_str() {
                                sparklines.insert(k.clone(), s.to_string());
                            }
                        }
                    }
                    lines.extend(render_unicode_table(&headers, &types, &rows, &sparklines, width));
                    if let Some(ft) = it.get("footer").and_then(|v| v.as_str()) {
                        lines.push(format!("{}{}{}", fg(FG_FAINT), ft, RESET));
                    }
                    lines.push(String::new());
                }
                "array" => {
                    lines.push(format!("{}{}◆ {}{}", BOLD, fg(ACCENT_AHEAD), title, RESET));
                    if let Some(arr) = it.get("lines").and_then(|v| v.as_array()) {
                        for l in arr {
                            if let Some(s) = l.as_str() {
                                let col = if s.starts_with("tendencia:") {
                                    ACCENT_AHEAD
                                } else {
                                    FG_SECONDARY
                                };
                                lines.push(format!("{}{}{}", fg(col), s, RESET));
                            }
                        }
                    }
                    lines.push(String::new());
                }
                "diagram" => {
                    lines.push(format!("{}{}◈ {}{}", BOLD, fg(ACCENT_CLEAN), title, RESET));
                    if let Some(arr) = it.get("lines").and_then(|v| v.as_array()) {
                        for l in arr {
                            if let Some(s) = l.as_str() {
                                let col = if s.trim() == "↓" {
                                    ACCENT_AHEAD
                                } else {
                                    FG_PRIMARY
                                };
                                lines.push(format!("{}{}{}", fg(col), s, RESET));
                            }
                        }
                    }
                    lines.push(String::new());
                }
                "stdout" => {
                    lines.push(format!("{}── stdout ──{}", fg(FG_FAINT), RESET));
                    if let Some(arr) = it.get("lines").and_then(|v| v.as_array()) {
                        for l in arr {
                            if let Some(s) = l.as_str() {
                                lines.push(format!("{}{}{}", fg(FG_SECONDARY), s, RESET));
                            }
                        }
                    }
                    lines.push(String::new());
                }
                "stderr" => {
                    lines.push(format!("{}── stderr ──{}", fg(ACCENT_DIRTY), RESET));
                    if let Some(arr) = it.get("lines").and_then(|v| v.as_array()) {
                        for l in arr {
                            if let Some(s) = l.as_str() {
                                lines.push(format!("{}{}{}", fg(ACCENT_DIRTY), s, RESET));
                            }
                        }
                    }
                    lines.push(String::new());
                }
                _ => {
                    if !title.is_empty() {
                        lines.push(format!("{}{}◆ {}{}", BOLD, fg(FG_MUTED), title, RESET));
                    }
                    if let Some(arr) = it.get("lines").and_then(|v| v.as_array()) {
                        for l in arr {
                            if let Some(s) = l.as_str() {
                                lines.push(format!("{}{}{}", fg(FG_PRIMARY), s, RESET));
                            }
                        }
                    }
                    lines.push(String::new());
                }
            }
        }
    }

    if lines.is_empty() && images.is_empty() {
        lines.push(format!("{}✓ Ejecutado sin salidas visibles{}", fg(ACCENT_CLEAN), RESET));
    }

    VisualOutput {
        lines,
        images,
        elapsed_ms,
        ok,
        subtitle: env_name.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_needs_tf_detection() {
        assert!(needs_tf("import tensorflow as tf\n"));
        assert!(needs_tf("from keras import layers\n"));
        assert!(!needs_tf("import numpy as np\n# tensorflow comment\n"));
    }

    #[test]
    fn test_py_bridge_pandas_and_matplotlib() {
        let mut mgr = PyWorkerManager::new();
        let code = "\
import pandas as pd
import matplotlib.pyplot as plt
df = pd.DataFrame({'a': [1,2,3], 'b': [4,5,6]})
show(df, 'tabla')
plt.figure()
plt.plot([1,2,3],[1,4,2])
plt.title('Plot Test')
plt.show()
";
        let out = mgr.exec_code(code, "test.py", None, 60, |_| {});
        assert!(out.ok, "{}", out.lines.join("\n"));
        assert_eq!(out.images.len(), 1);
        assert!(out.images[0].1.is_file());
        assert!(out.lines.join("\n").contains('┌'));
        let _ = std::fs::remove_file(&out.images[0].1);
    }
}
