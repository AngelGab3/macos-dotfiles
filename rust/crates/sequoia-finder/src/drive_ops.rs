use sequoia_core::macos::{resolve_bin, run_command_timeout};
use serde::Deserialize;
use std::collections::HashMap;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DriveEntry {
    pub id: String,
    pub name: String,
    pub path: String,
    pub is_dir: bool,
    pub size: u64,
    pub mime_type: String,
    pub mod_time: String,
}

#[derive(Debug, Clone)]
pub enum DriveStatus {
    Ready(Vec<DriveEntry>),
    NotInstalled,
    NotConfigured,
    Error(String),
}

#[derive(Debug, Deserialize)]
struct RcloneItem {
    #[serde(rename = "ID", default)]
    id: String,
    #[serde(rename = "Name", default)]
    name: String,
    #[serde(rename = "Path", default)]
    path: String,
    #[serde(rename = "IsDir", default)]
    is_dir: bool,
    #[serde(rename = "Size", default)]
    size: i64,
    #[serde(rename = "MimeType", default)]
    mime_type: String,
    #[serde(rename = "ModTime", default)]
    mod_time: String,
}

pub struct DriveCache {
    entries: HashMap<String, (Instant, Vec<DriveEntry>)>,
    ttl: Duration,
}

impl Default for DriveCache {
    fn default() -> Self {
        Self::new()
    }
}

impl DriveCache {
    pub fn new() -> Self {
        Self {
            entries: HashMap::new(),
            ttl: Duration::from_secs(60),
        }
    }

    pub fn get(&self, key: &str) -> Option<&Vec<DriveEntry>> {
        let (ts, data) = self.entries.get(key)?;
        if ts.elapsed() < self.ttl {
            Some(data)
        } else {
            None
        }
    }

    pub fn insert(&mut self, key: String, data: Vec<DriveEntry>) {
        self.entries.insert(key, (Instant::now(), data));
    }

    pub fn invalidate(&mut self, key: &str) {
        self.entries.remove(key);
    }

    pub fn clear(&mut self) {
        self.entries.clear();
    }
}

pub fn rclone_bin() -> String {
    resolve_bin("rclone", &["/opt/homebrew/bin/rclone", "/usr/local/bin/rclone"])
}

pub fn is_rclone_installed() -> bool {
    let bin = rclone_bin();
    Path::new(&bin).is_file()
        || Command::new(&bin)
            .arg("version")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .map(|s| s.success())
            .unwrap_or(false)
}

pub fn detect_drive_remote() -> Option<String> {
    let bin = rclone_bin();
    let mut cmd_long = Command::new(&bin);
    cmd_long.args(["listremotes", "--long"]);
    if let Ok(out) = run_command_timeout(&mut cmd_long, Duration::from_secs(4)) {
        if out.status.success() {
            let txt = String::from_utf8_lossy(&out.stdout);
            let mut first_drive: Option<String> = None;
            for line in txt.lines() {
                let mut parts = line.split_whitespace();
                let Some(rem_raw) = parts.next() else {
                    continue;
                };
                let kind = parts.next().unwrap_or("");
                let name = rem_raw.trim_end_matches(':');
                if name.is_empty() {
                    continue;
                }
                if name == "gdrive" && kind == "drive" {
                    return Some(name.to_string());
                }
                if kind == "drive" && first_drive.is_none() {
                    first_drive = Some(name.to_string());
                }
            }
            if first_drive.is_some() {
                return first_drive;
            }
        }
    }

    // Fallback to plain listremotes
    let mut cmd = Command::new(&bin);
    cmd.args(["listremotes"]);
    if let Ok(out) = run_command_timeout(&mut cmd, Duration::from_secs(4)) {
        if out.status.success() {
            let txt = String::from_utf8_lossy(&out.stdout);
            for line in txt.lines() {
                let name = line.trim().trim_end_matches(':');
                if name == "gdrive" {
                    return Some("gdrive".to_string());
                }
            }
        }
    }
    None
}

pub fn parse_lsjson(raw: &str) -> Result<Vec<DriveEntry>, String> {
    let items: Vec<RcloneItem> =
        serde_json::from_str(raw).map_err(|e| format!("JSON inválido de rclone: {}", e))?;
    let mut out: Vec<DriveEntry> = items
        .into_iter()
        .map(|it| DriveEntry {
            id: it.id,
            name: it.name,
            path: it.path,
            is_dir: it.is_dir,
            size: if it.size > 0 { it.size as u64 } else { 0 },
            mime_type: it.mime_type,
            mod_time: it.mod_time,
        })
        .collect();
    out.sort_by(|a, b| {
        (!a.is_dir)
            .cmp(&(!b.is_dir))
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    Ok(out)
}

pub fn list_drive_dir(remote: &str, rel_path: &str) -> DriveStatus {
    if !is_rclone_installed() {
        return DriveStatus::NotInstalled;
    }
    let clean = rel_path.trim_matches('/');
    let target = if clean.is_empty() {
        format!("{}:", remote)
    } else {
        format!("{}:{}", remote, clean)
    };
    let bin = rclone_bin();
    let mut cmd = Command::new(&bin);
    cmd.args(["lsjson", &target, "--fast-list"]);
    match run_command_timeout(&mut cmd, Duration::from_secs(15)) {
        Ok(out) => {
            if !out.status.success() {
                let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
                let low = err.to_lowercase();
                if low.contains("didn't find section in config file")
                    || low.contains("config file not found")
                {
                    return DriveStatus::NotConfigured;
                }
                return DriveStatus::Error(if err.is_empty() {
                    "Error al consultar Google Drive".into()
                } else {
                    err.lines().next().unwrap_or(&err).to_string()
                });
            }
            let stdout = String::from_utf8_lossy(&out.stdout);
            match parse_lsjson(&stdout) {
                Ok(mut entries) => {
                    // Ensure path includes rel_path prefix when inside subfolders
                    if !clean.is_empty() {
                        for e in &mut entries {
                            if !e.path.contains('/') {
                                e.path = format!("{}/{}", clean, e.name);
                            }
                        }
                    }
                    DriveStatus::Ready(entries)
                }
                Err(e) => DriveStatus::Error(e),
            }
        }
        Err(e) => DriveStatus::Error(format!("Timeout o error rclone: {}", e)),
    }
}

pub fn is_colab_entry(entry: &DriveEntry) -> bool {
    entry.name.to_lowercase().ends_with(".ipynb")
        || entry.mime_type == "application/vnd.google.colaboratory"
}

pub fn drive_web_url(entry: &DriveEntry) -> String {
    if entry.id.is_empty() {
        return "https://drive.google.com/drive/my-drive".to_string();
    }
    if entry.is_dir {
        return format!("https://drive.google.com/drive/folders/{}", entry.id);
    }
    if is_colab_entry(entry) {
        return format!("https://colab.research.google.com/drive/{}", entry.id);
    }
    match entry.mime_type.as_str() {
        "application/vnd.google-apps.document" => {
            format!("https://docs.google.com/document/d/{}/edit", entry.id)
        }
        "application/vnd.google-apps.spreadsheet" => {
            format!("https://docs.google.com/spreadsheets/d/{}/edit", entry.id)
        }
        "application/vnd.google-apps.presentation" => {
            format!("https://docs.google.com/presentation/d/{}/edit", entry.id)
        }
        "application/vnd.google-apps.drawing" => {
            format!("https://docs.google.com/drawings/d/{}/edit", entry.id)
        }
        _ => format!("https://drive.google.com/file/d/{}/view", entry.id),
    }
}

pub fn open_drive_in_browser(entry: &DriveEntry) -> (bool, String) {
    let url = drive_web_url(entry);
    let ok = Command::new("open")
        .arg(&url)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .is_ok();
    let dest = if is_colab_entry(entry) {
        "Google Colab"
    } else if entry.is_dir {
        "Drive (carpeta)"
    } else {
        "navegador"
    };
    if ok {
        (true, format!("Abriendo {} en {}", entry.name, dest))
    } else {
        (false, format!("No se pudo abrir {}", url))
    }
}

pub fn open_drive_folder_web(_remote: &str, rel_path: &str, folder_id: Option<&str>) -> (bool, String) {
    let url = match folder_id {
        Some(id) if !id.is_empty() && !rel_path.trim_matches('/').is_empty() => {
            format!("https://drive.google.com/drive/folders/{}", id)
        }
        _ => "https://drive.google.com/drive/my-drive".to_string(),
    };
    let ok = Command::new("open")
        .arg(&url)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .is_ok();
    if ok {
        (true, "Carpeta abierta en Google Drive".to_string())
    } else {
        (false, "No se pudo abrir el navegador".to_string())
    }
}

pub fn download_drive_entry(remote: &str, entry: &DriveEntry, dest_dir: &Path) -> (bool, String) {
    let bin = rclone_bin();
    let src = format!("{}:{}", remote, entry.path.trim_start_matches('/'));
    let mut cmd = Command::new(&bin);
    cmd.args(["copy", &src]).arg(dest_dir);
    match run_command_timeout(&mut cmd, Duration::from_secs(120)) {
        Ok(out) if out.status.success() => (
            true,
            format!("✓ Descargado en Downloads: {}", entry.name),
        ),
        Ok(out) => {
            let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
            (
                false,
                format!(
                    "Error al descargar: {}",
                    err.lines().next().unwrap_or("falló rclone")
                ),
            )
        }
        Err(e) => (false, format!("Error al descargar: {}", e)),
    }
}

pub fn upload_local_to_drive(
    remote: &str,
    local_path: &Path,
    drive_rel_dir: &str,
) -> (bool, String) {
    let bin = rclone_bin();
    let clean = drive_rel_dir.trim_matches('/');
    let dest = if clean.is_empty() {
        format!("{}:", remote)
    } else {
        format!("{}:{}", remote, clean)
    };
    let nm = local_path
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let mut cmd = Command::new(&bin);
    cmd.arg("copy").arg(local_path).arg(&dest);
    match run_command_timeout(&mut cmd, Duration::from_secs(120)) {
        Ok(out) if out.status.success() => {
            let where_str = if clean.is_empty() {
                "Mi unidad"
            } else {
                clean
            };
            (true, format!("✓ Subido a Drive/{}: {}", where_str, nm))
        }
        Ok(out) => {
            let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
            (
                false,
                format!(
                    "Error al subir: {}",
                    err.lines().next().unwrap_or("falló rclone")
                ),
            )
        }
        Err(e) => (false, format!("Error al subir: {}", e)),
    }
}

pub fn trash_drive_args(remote: &str, entry: &DriveEntry) -> Vec<String> {
    let sub = if entry.is_dir { "purge" } else { "deletefile" };
    let target = format!("{}:{}", remote, entry.path.trim_start_matches('/'));
    vec![
        sub.to_string(),
        "--drive-use-trash=true".to_string(),
        target,
    ]
}

pub fn trash_drive_entry(remote: &str, entry: &DriveEntry) -> (bool, String) {
    let bin = rclone_bin();
    let args = trash_drive_args(remote, entry);
    let mut cmd = Command::new(&bin);
    cmd.args(&args);
    match run_command_timeout(&mut cmd, Duration::from_secs(60)) {
        Ok(out) if out.status.success() => (
            true,
            format!("✓ Enviado a Papelera de Drive: {}", entry.name),
        ),
        Ok(out) => {
            let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
            (
                false,
                format!(
                    "Error al borrar en Drive: {}",
                    err.lines().next().unwrap_or("falló rclone")
                ),
            )
        }
        Err(e) => (false, format!("Error al borrar en Drive: {}", e)),
    }
}

pub fn friendly_mime_label(entry: &DriveEntry) -> &'static str {
    if entry.is_dir {
        return "Carpeta";
    }
    if is_colab_entry(entry) {
        return "Colab";
    }
    match entry.mime_type.as_str() {
        "application/vnd.google-apps.document" => "Google Doc",
        "application/vnd.google-apps.spreadsheet" => "Google Sheet",
        "application/vnd.google-apps.presentation" => "Google Slides",
        "application/vnd.google-apps.drawing" => "Google Draw",
        "application/pdf" => "PDF",
        m if m.starts_with("image/") => "Imagen",
        m if m.starts_with("video/") => "Video",
        m if m.starts_with("audio/") => "Audio",
        "text/markdown" => "Markdown",
        "text/plain" => "Texto",
        _ => {
            let low = entry.name.to_lowercase();
            if low.ends_with(".pdf") {
                "PDF"
            } else if low.ends_with(".md") {
                "Markdown"
            } else if low.ends_with(".py") {
                "Python"
            } else if low.ends_with(".tex") {
                "LaTeX"
            } else if low.ends_with(".zip") || low.ends_with(".tar.gz") {
                "Archivo comprimido"
            } else {
                "Archivo"
            }
        }
    }
}

pub fn format_drive_mod_time(iso: &str) -> String {
    if iso.len() >= 10 {
        if let Some((date, rest)) = iso.split_once('T') {
            if rest.len() >= 5 {
                return format!("{} {}", date, &rest[..5]);
            }
            return date.to_string();
        }
    }
    iso.to_string()
}

pub fn icon_for_drive_entry(entry: &DriveEntry) -> (&'static str, &'static str) {
    use crate::theme::{ACCENT_AHEAD, ACCENT_CLEAN, ACCENT_DIRTY, ACCENT_ERR, FG_SECONDARY};
    if entry.is_dir {
        return ("\u{f07b}", ACCENT_AHEAD);
    }
    if is_colab_entry(entry) {
        return ("\u{e73c}", ACCENT_DIRTY);
    }
    match entry.mime_type.as_str() {
        "application/vnd.google-apps.document" => ("\u{f15c}", ACCENT_AHEAD),
        "application/vnd.google-apps.spreadsheet" => ("\u{f1c3}", ACCENT_CLEAN),
        "application/vnd.google-apps.presentation" => ("\u{f1c4}", ACCENT_DIRTY),
        "application/pdf" => ("\u{f1c1}", ACCENT_ERR),
        m if m.starts_with("image/") => ("\u{f1c5}", ACCENT_DIRTY),
        m if m.starts_with("audio/") => ("\u{f001}", ACCENT_CLEAN),
        m if m.starts_with("video/") => ("\u{f03d}", ACCENT_ERR),
        _ => {
            let low = entry.name.to_lowercase();
            if low.ends_with(".pdf") {
                ("\u{f1c1}", ACCENT_ERR)
            } else if low.ends_with(".py") {
                ("\u{e73c}", ACCENT_AHEAD)
            } else if low.ends_with(".md") || low.ends_with(".txt") {
                ("\u{f15c}", FG_SECONDARY)
            } else {
                ("\u{f15b}", FG_SECONDARY)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mk(id: &str, name: &str, is_dir: bool, mime: &str) -> DriveEntry {
        DriveEntry {
            id: id.into(),
            name: name.into(),
            path: name.into(),
            is_dir,
            size: 1024,
            mime_type: mime.into(),
            mod_time: "2026-12-27T12:34:56Z".into(),
        }
    }

    #[test]
    fn test_drive_web_urls() {
        assert_eq!(
            drive_web_url(&mk("fld1", "Estudio", true, "inode/directory")),
            "https://drive.google.com/drive/folders/fld1"
        );
        assert_eq!(
            drive_web_url(&mk("nb1", "simulacion.ipynb", false, "application/json")),
            "https://colab.research.google.com/drive/nb1"
        );
        assert_eq!(
            drive_web_url(&mk(
                "doc1",
                "Notas",
                false,
                "application/vnd.google-apps.document"
            )),
            "https://docs.google.com/document/d/doc1/edit"
        );
        assert_eq!(
            drive_web_url(&mk(
                "sh1",
                "Datos",
                false,
                "application/vnd.google-apps.spreadsheet"
            )),
            "https://docs.google.com/spreadsheets/d/sh1/edit"
        );
        assert_eq!(
            drive_web_url(&mk(
                "sl1",
                "Clase",
                false,
                "application/vnd.google-apps.presentation"
            )),
            "https://docs.google.com/presentation/d/sl1/edit"
        );
        assert_eq!(
            drive_web_url(&mk("pdf1", "libro.pdf", false, "application/pdf")),
            "https://drive.google.com/file/d/pdf1/view"
        );
    }

    #[test]
    fn test_parse_lsjson_sorts_dirs_first() {
        let json = r#"[
            {"ID":"2","Name":"zeta.pdf","Path":"zeta.pdf","IsDir":false,"Size":500,"MimeType":"application/pdf","ModTime":"2026-10-01T10:00:00Z"},
            {"ID":"1","Name":"Apuntes","Path":"Apuntes","IsDir":true,"Size":-1,"MimeType":"inode/directory","ModTime":"2026-10-02T10:00:00Z"},
            {"ID":"3","Name":"alpha.ipynb","Path":"alpha.ipynb","IsDir":false,"Size":200,"MimeType":"application/octet-stream","ModTime":"2026-10-03T10:00:00Z"}
        ]"#;
        let parsed = parse_lsjson(json).expect("should parse");
        assert_eq!(parsed.len(), 3);
        assert_eq!(parsed[0].name, "Apuntes");
        assert!(parsed[0].is_dir);
        assert_eq!(parsed[0].size, 0);
        assert_eq!(parsed[1].name, "alpha.ipynb");
        assert!(is_colab_entry(&parsed[1]));
        assert_eq!(parsed[2].name, "zeta.pdf");
    }

    #[test]
    fn test_trash_drive_args() {
        let file = mk("f1", "notas.pdf", false, "application/pdf");
        assert_eq!(
            trash_drive_args("gdrive", &file),
            vec!["deletefile", "--drive-use-trash=true", "gdrive:notas.pdf"]
        );
        let mut dir = mk("d1", "Viejo", true, "inode/directory");
        dir.path = "Estudio/Viejo".into();
        assert_eq!(
            trash_drive_args("gdrive", &dir),
            vec!["purge", "--drive-use-trash=true", "gdrive:Estudio/Viejo"]
        );
    }
}
