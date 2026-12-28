use chrono::Local;
use sequoia_core::config::home_dir;
use sequoia_core::macos::{resolve_bin, run_command_timeout};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NotebookItem {
    pub id: String,
    pub title: String,
    pub source_count: usize,
    pub updated: String,
    pub url: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SourceItem {
    pub id: String,
    pub title: String,
    pub kind: String,
    pub status: String,
    pub selected: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StudioArtifact {
    pub id: String,
    pub kind: String,
    pub title: String,
    pub status: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChatMessage {
    pub role: String,
    pub content: String,
    pub citations: Vec<String>,
    pub timestamp: String,
    #[serde(default)]
    pub conversation_id: Option<String>,
}

pub fn nlm_bin() -> String {
    let local_nlm = format!("{}/.local/bin/nlm", home_dir().display());
    resolve_bin("nlm", &[&local_nlm, "/opt/homebrew/bin/nlm", "/usr/local/bin/nlm"])
}

pub fn is_nlm_installed() -> bool {
    let bin = nlm_bin();
    Path::new(&bin).is_file()
        || Command::new(&bin)
            .arg("--version")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .map(|s| s.success())
            .unwrap_or(false)
}

pub fn notebook_web_url(notebook_id: &str) -> String {
    format!("https://notebooklm.google.com/notebook/{}", notebook_id)
}

fn run_nlm(args: &[&str], timeout_secs: u64) -> Result<String, String> {
    if !is_nlm_installed() {
        return Err("nlm no está instalado (uv tool install notebooklm-mcp-cli)".into());
    }
    let bin = nlm_bin();
    let mut cmd = Command::new(&bin);
    cmd.args(args);
    match run_command_timeout(&mut cmd, Duration::from_secs(timeout_secs)) {
        Ok(out) => {
            let stdout = String::from_utf8_lossy(&out.stdout).to_string();
            let stderr = String::from_utf8_lossy(&out.stderr).to_string();
            if out.status.success() {
                Ok(stdout)
            } else {
                let msg = if !stderr.trim().is_empty() {
                    stderr.trim().to_string()
                } else {
                    stdout.trim().to_string()
                };
                Err(if msg.is_empty() {
                    format!("nlm falló (código {:?})", out.status.code())
                } else {
                    msg
                })
            }
        }
        Err(e) => Err(format!("Error ejecutando nlm: {}", e)),
    }
}

pub fn check_auth() -> (bool, String) {
    if !is_nlm_installed() {
        return (
            false,
            "nlm no está instalado (uv tool install notebooklm-mcp-cli)".into(),
        );
    }
    match run_nlm(&["login", "--check"], 15) {
        Ok(out) => {
            let line = out
                .lines()
                .map(|l| l.trim())
                .find(|l| !l.is_empty())
                .unwrap_or("Autenticado")
                .to_string();
            (true, line)
        }
        Err(err) => {
            let short = err
                .lines()
                .map(|l| l.trim())
                .find(|l| !l.is_empty())
                .unwrap_or("No autenticado")
                .to_string();
            (false, short)
        }
    }
}

fn val_str(v: &Value, keys: &[&str]) -> String {
    for k in keys {
        if let Some(s) = v.get(*k).and_then(|x| x.as_str()) {
            if !s.is_empty() {
                return s.to_string();
            }
        }
    }
    String::new()
}

fn extract_array<'a>(v: &'a Value, keys: &[&str]) -> Option<&'a Vec<Value>> {
    if let Some(arr) = v.as_array() {
        return Some(arr);
    }
    for k in keys {
        if let Some(arr) = v.get(*k).and_then(|x| x.as_array()) {
            return Some(arr);
        }
    }
    None
}

pub fn parse_notebooks_json(raw: &str) -> Result<Vec<NotebookItem>, String> {
    let v: Value =
        serde_json::from_str(raw.trim()).map_err(|e| format!("JSON inválido (notebooks): {}", e))?;
    let Some(arr) = extract_array(&v, &["notebooks", "items", "data", "results"]) else {
        return Ok(Vec::new());
    };
    let mut out = Vec::new();
    for item in arr {
        let id = val_str(item, &["id", "notebook_id", "uuid"]);
        if id.is_empty() {
            continue;
        }
        let title = {
            let t = val_str(item, &["title", "name", "display_name"]);
            if t.is_empty() {
                "(Sin título)".into()
            } else {
                t
            }
        };
        let source_count = item
            .get("source_count")
            .or_else(|| item.get("sources_count"))
            .and_then(|x| x.as_u64())
            .map(|n| n as usize)
            .or_else(|| {
                item.get("sources")
                    .and_then(|x| x.as_array())
                    .map(|a| a.len())
            })
            .unwrap_or(0);
        let updated = val_str(item, &["updated_at", "modified_at", "updated", "created_at"]);
        out.push(NotebookItem {
            url: notebook_web_url(&id),
            id,
            title,
            source_count,
            updated,
        });
    }
    Ok(out)
}

pub fn list_notebooks() -> Result<Vec<NotebookItem>, String> {
    let raw = run_nlm(&["notebook", "list", "--json"], 25)?;
    parse_notebooks_json(&raw)
}

pub fn create_notebook(title: &str) -> Result<NotebookItem, String> {
    let t = title.trim();
    if t.is_empty() {
        return Err("Escribe un título para el cuaderno".into());
    }
    let raw = run_nlm(&["notebook", "create", t, "--json"], 25);
    let out = match raw {
        Ok(s) => s,
        Err(_) => run_nlm(&["notebook", "create", t], 25)?,
    };
    if let Ok(v) = serde_json::from_str::<Value>(out.trim()) {
        let obj = v.get("notebook").unwrap_or(&v);
        let id = val_str(obj, &["id", "notebook_id", "uuid"]);
        if !id.is_empty() {
            return Ok(NotebookItem {
                url: notebook_web_url(&id),
                id,
                title: {
                    let nt = val_str(obj, &["title", "name"]);
                    if nt.is_empty() { t.into() } else { nt }
                },
                source_count: 0,
                updated: Local::now().format("%Y-%m-%d").to_string(),
            });
        }
    }
    // Fallback: re-list notebooks and grab matching title
    let nbs = list_notebooks()?;
    nbs.into_iter()
        .find(|n| n.title.eq_ignore_ascii_case(t))
        .ok_or_else(|| "Cuaderno creado, refresca con r".into())
}

pub fn rename_notebook(id: &str, new_title: &str) -> Result<String, String> {
    run_nlm(&["notebook", "rename", id, new_title.trim()], 25)?;
    Ok(format!("✓ Cuaderno renombrado a {}", new_title.trim()))
}

pub fn delete_notebook(id: &str) -> Result<String, String> {
    run_nlm(&["notebook", "delete", id, "--confirm"], 25)?;
    Ok("✓ Cuaderno eliminado".into())
}

pub fn parse_sources_json(raw: &str) -> Result<Vec<SourceItem>, String> {
    let v: Value =
        serde_json::from_str(raw.trim()).map_err(|e| format!("JSON inválido (sources): {}", e))?;
    let Some(arr) = extract_array(&v, &["sources", "items", "data"]) else {
        return Ok(Vec::new());
    };
    let mut out = Vec::new();
    for item in arr {
        let id = val_str(item, &["id", "source_id", "uuid"]);
        if id.is_empty() {
            continue;
        }
        let title = {
            let t = val_str(item, &["title", "name", "display_name", "url"]);
            if t.is_empty() { id.clone() } else { t }
        };
        let kind = {
            let k = val_str(item, &["type", "kind", "source_type"]);
            if k.is_empty() { "doc".into() } else { k }
        };
        let status = {
            let s = val_str(item, &["status", "state"]);
            if s.is_empty() { "ready".into() } else { s }
        };
        out.push(SourceItem {
            id,
            title,
            kind,
            status,
            selected: true,
        });
    }
    Ok(out)
}

pub fn list_sources(notebook_id: &str) -> Result<Vec<SourceItem>, String> {
    let raw = run_nlm(&["source", "list", notebook_id, "--json"], 25)?;
    parse_sources_json(&raw)
}

pub fn add_source_auto(notebook_id: &str, input: &str) -> Result<String, String> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return Err("Ruta o URL vacía".into());
    }
    let low = trimmed.to_lowercase();
    if low.starts_with("http://") || low.starts_with("https://") {
        if low.contains("youtube.com/") || low.contains("youtu.be/") {
            run_nlm(&["source", "add", notebook_id, "--youtube", trimmed, "--wait"], 120)?;
            return Ok("✓ Video de YouTube añadido".into());
        }
        run_nlm(&["source", "add", notebook_id, "--url", trimmed, "--wait"], 120)?;
        return Ok("✓ URL añadida como fuente".into());
    }
    let p = Path::new(trimmed);
    if p.is_file() {
        run_nlm(&["source", "add", notebook_id, "--file", trimmed, "--wait"], 180)?;
        let nm = p
            .file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| trimmed.to_string());
        return Ok(format!("✓ Fuente añadida: {}", nm));
    }
    // Treat as raw text snippet
    run_nlm(
        &[
            "source",
            "add",
            notebook_id,
            "--text",
            trimmed,
            "--title",
            "Nota rápida",
        ],
        60,
    )?;
    Ok("✓ Texto añadido como fuente".into())
}

pub fn delete_source(notebook_id: &str, source_id: &str) -> Result<String, String> {
    match run_nlm(&["source", "delete", notebook_id, source_id, "--confirm"], 30) {
        Ok(_) => Ok("✓ Fuente eliminada".into()),
        Err(_) => {
            run_nlm(&["source", "delete", source_id, "--confirm"], 30)?;
            Ok("✓ Fuente eliminada".into())
        }
    }
}

pub fn parse_query_response(raw: &str) -> ChatMessage {
    let ts = Local::now().format("%H:%M").to_string();
    if let Ok(v) = serde_json::from_str::<Value>(raw.trim()) {
        let obj = v.get("value").unwrap_or(&v);
        let content = {
            let a = val_str(obj, &["answer", "response", "text", "content", "message"]);
            if a.is_empty() {
                raw.trim().to_string()
            } else {
                a
            }
        };
        let conv_id = {
            let c = val_str(obj, &["conversation_id", "conv_id"]);
            if c.is_empty() { None } else { Some(c) }
        };
        let mut citations = Vec::new();
        if let Some(arr) = obj
            .get("citations")
            .or_else(|| obj.get("references"))
            .or_else(|| obj.get("sources"))
            .and_then(|x| x.as_array())
        {
            for (i, c) in arr.iter().enumerate() {
                if let Some(s) = c.as_str() {
                    citations.push(format!("[{}] {}", i + 1, s));
                } else {
                    let t = val_str(c, &["title", "source_title", "text", "quote", "source_id"]);
                    if !t.is_empty() {
                        citations.push(format!("[{}] {}", i + 1, t));
                    }
                }
            }
        }
        return ChatMessage {
            role: "assistant".into(),
            content,
            citations,
            timestamp: ts,
            conversation_id: conv_id,
        };
    }
    ChatMessage {
        role: "assistant".into(),
        content: raw.trim().to_string(),
        citations: Vec::new(),
        timestamp: ts,
        conversation_id: None,
    }
}

pub fn query_notebook(
    notebook_id: &str,
    question: &str,
    source_ids: Option<&[String]>,
    conversation_id: Option<&str>,
) -> Result<ChatMessage, String> {
    let mut args = vec!["notebook", "query", notebook_id, question, "--json"];
    let sids_joined = source_ids
        .filter(|s| !s.is_empty())
        .map(|s| s.join(","));
    if let Some(ref sids) = sids_joined {
        args.push("--source-ids");
        args.push(sids);
    }
    if let Some(cid) = conversation_id.filter(|s| !s.is_empty()) {
        args.push("--conversation-id");
        args.push(cid);
    }
    let raw = run_nlm(&args, 150)?;
    Ok(parse_query_response(&raw))
}

pub fn parse_studio_json(raw: &str) -> Result<Vec<StudioArtifact>, String> {
    let v: Value =
        serde_json::from_str(raw.trim()).map_err(|e| format!("JSON inválido (studio): {}", e))?;
    let Some(arr) = extract_array(&v, &["artifacts", "items", "studio", "data"]) else {
        return Ok(Vec::new());
    };
    let mut out = Vec::new();
    for item in arr {
        let id = val_str(item, &["id", "artifact_id", "uuid", "note_id"]);
        let kind = {
            let k = val_str(item, &["type", "kind", "artifact_type"]);
            if k.is_empty() { "artifact".into() } else { k }
        };
        let title = {
            let t = val_str(item, &["title", "name"]);
            if t.is_empty() { kind.clone() } else { t }
        };
        let status = {
            let s = val_str(item, &["status", "state"]);
            if s.is_empty() { "ready".into() } else { s }
        };
        out.push(StudioArtifact {
            id,
            kind,
            title,
            status,
        });
    }
    Ok(out)
}

pub fn list_studio(notebook_id: &str) -> Result<Vec<StudioArtifact>, String> {
    let raw = run_nlm(&["studio", "status", notebook_id, "--json"], 25)?;
    parse_studio_json(&raw)
}

pub fn create_studio(
    notebook_id: &str,
    kind: &str,
    focus: Option<&str>,
) -> Result<String, String> {
    let mut args = Vec::new();
    match kind {
        "audio" => {
            args.extend_from_slice(&["audio", "create", notebook_id, "--confirm"]);
            if let Some(f) = focus.filter(|s| !s.trim().is_empty()) {
                args.extend_from_slice(&["--focus", f.trim()]);
            }
        }
        "flashcards" => {
            args.extend_from_slice(&["flashcards", "create", notebook_id, "--confirm"]);
            if let Some(f) = focus.filter(|s| !s.trim().is_empty()) {
                args.extend_from_slice(&["--focus", f.trim()]);
            }
        }
        "quiz" => {
            args.extend_from_slice(&["quiz", "create", notebook_id, "--confirm"]);
            if let Some(f) = focus.filter(|s| !s.trim().is_empty()) {
                args.extend_from_slice(&["--focus", f.trim()]);
            }
        }
        "mindmap" => {
            args.extend_from_slice(&["mindmap", "create", notebook_id, "--confirm"]);
            if let Some(f) = focus.filter(|s| !s.trim().is_empty()) {
                args.extend_from_slice(&["--title", f.trim()]);
            }
        }
        "study_guide" => {
            args.extend_from_slice(&[
                "report",
                "create",
                notebook_id,
                "--format",
                "Study Guide",
                "--confirm",
            ]);
        }
        "briefing" => {
            args.extend_from_slice(&[
                "report",
                "create",
                notebook_id,
                "--format",
                "Briefing Doc",
                "--confirm",
            ]);
        }
        other => return Err(format!("Tipo Studio no soportado: {}", other)),
    }
    run_nlm(&args, 180)?;
    Ok(format!("✓ Generación iniciada: {}", kind))
}

pub fn downloads_cache_dir() -> PathBuf {
    let d = home_dir().join(".cache").join("sequoia-notebook");
    let _ = fs::create_dir_all(&d);
    d
}

pub fn download_studio(
    notebook_id: &str,
    artifact_id: Option<&str>,
    kind: &str,
    out_dir: &Path,
) -> Result<PathBuf, String> {
    let _ = fs::create_dir_all(out_dir);
    let low = kind.to_lowercase();
    let (sub, ext, extra_fmt): (&str, &str, Option<&str>) = if low.contains("audio") {
        ("audio", "m4a", None)
    } else if low.contains("flashcard") {
        ("flashcards", "md", Some("markdown"))
    } else if low.contains("quiz") {
        ("quiz", "md", Some("markdown"))
    } else if low.contains("mind") {
        ("mind-map", "json", None)
    } else {
        ("report", "md", None)
    };
    let short_id: String = notebook_id.chars().take(8).collect();
    let out_path = out_dir.join(format!("{}_{}.{}", short_id, sub, ext));
    let out_s = out_path.to_string_lossy().into_owned();
    let mut args = vec!["download", sub, notebook_id, "--output", &out_s];
    if let Some(fmt) = extra_fmt {
        args.push("--format");
        args.push(fmt);
    }
    if let Some(aid) = artifact_id.filter(|s| !s.is_empty()) {
        args.push("--id");
        args.push(aid);
    }
    if sub == "audio" {
        args.push("--no-progress");
    }
    run_nlm(&args, 180)?;
    Ok(out_path)
}

pub fn slugify(title: &str) -> String {
    let mut out = String::new();
    let mut last_dash = false;
    for c in title.trim().to_lowercase().chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c);
            last_dash = false;
        } else if !last_dash && !out.is_empty() {
            out.push('-');
            last_dash = true;
        }
    }
    out.trim_matches('-').to_string()
}

pub fn export_to_obsidian(title: &str, content: &str, prefix: &str) -> Result<PathBuf, String> {
    let dir = home_dir().join("Notes").join("notebooklm");
    fs::create_dir_all(&dir).map_err(|e| format!("No se pudo crear ~/Notes/notebooklm: {}", e))?;
    let slug = {
        let s = slugify(title);
        if s.is_empty() { "nota".into() } else { s }
    };
    let date = Local::now().format("%Y-%m-%d").to_string();
    let fname = if prefix.is_empty() {
        format!("{}-{}.md", date, slug)
    } else {
        format!("{}-{}-{}.md", prefix, date, slug)
    };
    let path = dir.join(fname);
    let md = format!(
        "---\nsource: notebooklm\ndate: {}\ntitle: \"{}\"\n---\n\n# {}\n\n{}\n",
        date,
        title.replace('"', "'"),
        title,
        content.trim()
    );
    fs::write(&path, md).map_err(|e| format!("Error guardando nota: {}", e))?;
    Ok(path)
}

pub fn render_mindmap_tree(json_raw: &str) -> Vec<String> {
    let Ok(v) = serde_json::from_str::<Value>(json_raw.trim()) else {
        return vec!["(No se pudo parsear JSON del Mind Map)".into()];
    };
    let mut out = Vec::new();
    fn walk(node: &Value, prefix: &str, is_last: bool, out: &mut Vec<String>) {
        let label = val_str(node, &["name", "title", "label", "text"]);
        let connector = if prefix.is_empty() {
            ""
        } else if is_last {
            "└── "
        } else {
            "├── "
        };
        if !label.is_empty() {
            out.push(format!("{}{}{}", prefix, connector, label));
        }
        let children = node
            .get("children")
            .or_else(|| node.get("nodes"))
            .or_else(|| node.get("branches"))
            .and_then(|x| x.as_array());
        if let Some(ch) = children {
            let child_prefix = if prefix.is_empty() {
                "  ".to_string()
            } else if is_last {
                format!("{}    ", prefix)
            } else {
                format!("{}│   ", prefix)
            };
            for (idx, c) in ch.iter().enumerate() {
                walk(c, &child_prefix, idx + 1 == ch.len(), out);
            }
        }
    }
    walk(&v, "", true, &mut out);
    if out.is_empty() {
        out.push("(Mind Map vacío)".into());
    }
    out
}

pub fn resolve_notebook_by_query(query: &str) -> Result<NotebookItem, String> {
    let nbs = list_notebooks()?;
    if nbs.is_empty() {
        return Err("No hay cuadernos en tu cuenta de NotebookLM".into());
    }
    let q = query.trim().to_lowercase();
    if let Some(exact) = nbs.iter().find(|n| n.id.to_lowercase() == q || n.title.to_lowercase() == q) {
        return Ok(exact.clone());
    }
    if let Some(part) = nbs.iter().find(|n| n.title.to_lowercase().contains(&q)) {
        return Ok(part.clone());
    }
    Err(format!("No se encontró cuaderno que coincida con '{}'", query))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_notebooks_json() {
        let raw = r#"[
            {"id":"abc-123","title":"Geometría Diferencial","source_count":5,"updated_at":"2026-12-01"},
            {"notebook_id":"def-456","name":"Física Cuántica","sources":[{},{}]}
        ]"#;
        let list = parse_notebooks_json(raw).unwrap();
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].id, "abc-123");
        assert_eq!(list[0].source_count, 5);
        assert_eq!(list[1].title, "Física Cuántica");
        assert_eq!(list[1].source_count, 2);
    }

    #[test]
    fn test_parse_sources_json() {
        let raw = r#"{"sources":[{"id":"s1","title":"Lee.pdf","type":"pdf","status":"ready"}]}"#;
        let s = parse_sources_json(raw).unwrap();
        assert_eq!(s.len(), 1);
        assert_eq!(s[0].title, "Lee.pdf");
        assert!(s[0].selected);
    }

    #[test]
    fn test_parse_query_response() {
        let raw = r#"{"answer":"Un tensor es un objeto multilineal.","conversation_id":"c-9","citations":[{"title":"Carroll.pdf"}]}"#;
        let msg = parse_query_response(raw);
        assert!(msg.content.contains("tensor"));
        assert_eq!(msg.conversation_id.as_deref(), Some("c-9"));
        assert_eq!(msg.citations.len(), 1);
        assert!(msg.citations[0].contains("Carroll.pdf"));
    }

    #[test]
    fn test_render_mindmap_tree() {
        let raw = r#"{"name":"Variedades","children":[{"name":"Cartas"},{"name":"Atlas"}]}"#;
        let lines = render_mindmap_tree(raw);
        assert_eq!(lines[0], "Variedades");
        assert!(lines[1].contains("Cartas"));
        assert!(lines[2].contains("Atlas"));
    }
}
