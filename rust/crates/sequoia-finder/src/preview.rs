use crate::git_ops::GitInfo;
use crate::theme::{
    fg, format_size, icon_for_entry, ACCENT_AHEAD, ACCENT_CLEAN, ACCENT_DIRTY, ACCENT_ERR, BOLD,
    FG_FAINT, FG_MUTED, FG_PRIMARY, FG_SECONDARY, RESET,
};
use base64::Engine;
use regex::Regex;
use sequoia_core::macos::{enriched_path, resolve_bin, run_command_timeout};
use sha1::{Digest, Sha1};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::Read;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

static QL_COUNTER: AtomicU64 = AtomicU64::new(1);

pub const CACHE_DIR: &str = "/tmp/sfinder_cache";

pub fn is_tex_ext(ext: &str) -> bool {
    matches!(ext, ".tex" | ".ltx")
}

pub fn is_pdf_ext(ext: &str) -> bool {
    ext == ".pdf"
}

pub fn is_img_ext(ext: &str) -> bool {
    matches!(
        ext,
        ".png" | ".jpg" | ".jpeg" | ".webp" | ".heic" | ".gif" | ".bmp" | ".tiff" | ".svg"
    )
}

pub fn is_audio_ext(ext: &str) -> bool {
    matches!(
        ext,
        ".m4a" | ".mp3" | ".flac" | ".wav" | ".opus" | ".ogg" | ".aac"
    )
}

pub fn is_code_ext(ext: &str) -> bool {
    matches!(
        ext,
        ".py"
            | ".lua"
            | ".js"
            | ".mjs"
            | ".cjs"
            | ".jsx"
            | ".ts"
            | ".tsx"
            | ".sh"
            | ".bash"
            | ".zsh"
            | ".fish"
            | ".c"
            | ".h"
            | ".cpp"
            | ".hpp"
            | ".rs"
            | ".go"
            | ".swift"
            | ".html"
            | ".css"
            | ".scss"
            | ".sql"
            | ".typ"
            | ".bib"
            | ".cls"
            | ".sty"
    )
}

static PAGE_COUNT_CACHE: LazyLock<Mutex<HashMap<(String, i64), usize>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));
static PDF_CACHE_INDEX: LazyLock<Mutex<HashMap<String, HashSet<PathBuf>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

fn ensure_cache_dir() -> PathBuf {
    let p = PathBuf::from(CACHE_DIR);
    let _ = fs::create_dir_all(&p);
    p
}

fn sha1_hex16(input: &str) -> String {
    let mut h = Sha1::new();
    h.update(input.as_bytes());
    let digest = h.finalize();
    digest[..8].iter().map(|b| format!("{:02x}", b)).collect()
}

fn gs_bin() -> String {
    resolve_bin("gs", &["/usr/local/bin/gs", "/opt/homebrew/bin/gs"])
}

fn sips_bin() -> String {
    resolve_bin("sips", &["/usr/bin/sips"])
}

fn ql_bin() -> String {
    resolve_bin("qlmanage", &["/usr/bin/qlmanage"])
}

// ── Kitty Graphics Protocol ─────────────────────────────────────────────────
pub fn in_kitty() -> bool {
    std::env::var("TERM").ok().as_deref() == Some("xterm-kitty")
        || std::env::var("KITTY_WINDOW_ID")
            .map(|s| !s.is_empty())
            .unwrap_or(false)
}

pub fn png_dimensions(png_path: &Path) -> Option<(u32, u32)> {
    let mut fh = fs::File::open(png_path).ok()?;
    let mut hdr = [0u8; 24];
    fh.read_exact(&mut hdr).ok()?;
    if &hdr[0..8] != b"\x89PNG\r\n\x1a\n" || &hdr[12..16] != b"IHDR" {
        return None;
    }
    let w = u32::from_be_bytes([hdr[16], hdr[17], hdr[18], hdr[19]]);
    let h = u32::from_be_bytes([hdr[20], hdr[21], hdr[22], hdr[23]]);
    if w > 0 && h > 0 {
        Some((w, h))
    } else {
        None
    }
}

pub fn kitty_clear_seq() -> &'static str {
    "\x1b_Ga=d,d=A,q=2\x1b\\"
}

pub struct KittyBox {
    pub row: usize,
    pub col: usize,
    pub cols: usize,
    pub rows: usize,
    pub cell_w: f64,
    pub cell_h: f64,
}

pub fn kitty_place_seq(png_path: &Path, rect: KittyBox, img_id: u32) -> String {
    let KittyBox {
        row,
        col,
        cols: box_cols,
        rows: box_rows,
        cell_w,
        cell_h,
    } = rect;
    if box_cols <= 1 || box_rows <= 1 || !png_path.is_file() {
        return String::new();
    }
    let mut fit_cols = box_cols;
    let mut fit_rows = box_rows;
    if let Some((img_w, img_h)) = png_dimensions(png_path) {
        if cell_w > 0.0 && cell_h > 0.0 {
            let box_px_w = box_cols as f64 * cell_w;
            let box_px_h = box_rows as f64 * cell_h;
            let scale = (box_px_w / img_w as f64).min(box_px_h / img_h as f64);
            let draw_px_w = img_w as f64 * scale;
            let draw_px_h = img_h as f64 * scale;
            fit_cols = ((draw_px_w / cell_w).round() as usize).clamp(1, box_cols);
            fit_rows = ((draw_px_h / cell_h).round() as usize).clamp(1, box_rows);
        }
    }
    let target_row = row + (box_rows.saturating_sub(fit_rows)) / 2;
    let target_col = col + (box_cols.saturating_sub(fit_cols)) / 2;
    let b64 = base64::engine::general_purpose::STANDARD
        .encode(png_path.to_string_lossy().as_bytes());
    format!(
        "\x1b[{};{}H\x1b_Ga=T,f=100,t=f,q=2,i={},C=1,c={},r={};{}\x1b\\",
        target_row, target_col, img_id, fit_cols, fit_rows, b64
    )
}

// ── PDF & Image rendering ───────────────────────────────────────────────────
fn mtime_ns(path: &Path) -> Option<i64> {
    let m = fs::metadata(path).ok()?;
    Some(m.mtime() * 1_000_000_000 + m.mtime_nsec())
}

pub fn get_pdf_page_count(pdf_path: &Path) -> usize {
    let Some(mt) = mtime_ns(pdf_path) else {
        return 1;
    };
    let p_str = pdf_path.to_string_lossy().into_owned();
    let key = (p_str.clone(), mt);
    if let Some(&cnt) = PAGE_COUNT_CACHE.lock().unwrap().get(&key) {
        return cnt;
    }

    let mut count = 1usize;
    let escaped = p_str
        .replace('\\', "\\\\")
        .replace('(', "\\(")
        .replace(')', "\\)");
    let ps_cmd = format!("({}) (r) file runpdfbegin pdfpagecount = quit", escaped);
    let mut gs_cmd = Command::new(gs_bin());
    gs_cmd
        .env("PATH", enriched_path())
        .args(["-q", "-dNODISPLAY", "-dNOSAFER", "-c", &ps_cmd]);
    if let Ok(out) = run_command_timeout(&mut gs_cmd, Duration::from_secs(6)) {
        if out.status.success() {
            let txt = String::from_utf8_lossy(&out.stdout);
            for line in txt.lines() {
                if let Ok(n) = line.trim().parse::<usize>() {
                    count = n.max(1);
                    break;
                }
            }
        }
    }

    PAGE_COUNT_CACHE.lock().unwrap().insert(key, count);
    count
}

pub fn invalidate_pdf_cache(pdf_path: &Path) {
    let p_str = pdf_path.to_string_lossy().into_owned();
    PAGE_COUNT_CACHE.lock().unwrap().retain(|k, _| k.0 != p_str);
    let files = PDF_CACHE_INDEX.lock().unwrap().remove(&p_str);
    if let Some(set) = files {
        for fp in set {
            let _ = fs::remove_file(fp);
        }
    }
}

fn ql_thumb_to_png(src: &Path, out_png: &Path) -> bool {
    let seq = QL_COUNTER.fetch_add(1, Ordering::Relaxed);
    let td = ensure_cache_dir().join(format!("ql_{}_{}", std::process::id(), seq));
    let _ = fs::create_dir_all(&td);
    let mut cmd = Command::new(ql_bin());
    cmd.env("PATH", enriched_path())
        .args(["-t", "-s", "900", "-o"])
        .arg(&td)
        .arg(src);
    let _ = run_command_timeout(&mut cmd, Duration::from_secs(8));
    let mut ok = false;
    if let Ok(rd) = fs::read_dir(&td) {
        for e in rd.flatten() {
            let p = e.path();
            if p.extension().and_then(|s| s.to_str()) == Some("png") {
                if fs::rename(&p, out_png).is_ok() || fs::copy(&p, out_png).is_ok() {
                    ok = true;
                }
                break;
            }
        }
    }
    let _ = fs::remove_dir_all(&td);
    ok
}

pub fn render_pdf_page(pdf_path: &Path, page: usize) -> Option<PathBuf> {
    let mt = mtime_ns(pdf_path)?;
    let cache = ensure_cache_dir();
    let digest = sha1_hex16(&format!("{}|{}|{}", pdf_path.display(), mt, page));
    let out_png = cache.join(format!("pdf_{}.png", digest));
    if out_png.is_file() && fs::metadata(&out_png).map(|m| m.len() > 0).unwrap_or(false) {
        return Some(out_png);
    }

    let mut gs_cmd = Command::new(gs_bin());
    gs_cmd
        .env("PATH", enriched_path())
        .args([
            "-q",
            "-dNOPAUSE",
            "-dBATCH",
            "-sDEVICE=png16m",
            "-r130",
            &format!("-dFirstPage={}", page),
            &format!("-dLastPage={}", page),
            &format!("-sOutputFile={}", out_png.display()),
        ])
        .arg(pdf_path);
    let ok_gs = run_command_timeout(&mut gs_cmd, Duration::from_secs(10))
        .map(|o| o.status.success())
        .unwrap_or(false);

    if ok_gs && out_png.is_file() && fs::metadata(&out_png).map(|m| m.len() > 0).unwrap_or(false) {
        PDF_CACHE_INDEX
            .lock()
            .unwrap()
            .entry(pdf_path.to_string_lossy().into_owned())
            .or_default()
            .insert(out_png.clone());
        return Some(out_png);
    }

    if page == 1 && ql_thumb_to_png(pdf_path, &out_png) {
        PDF_CACHE_INDEX
            .lock()
            .unwrap()
            .entry(pdf_path.to_string_lossy().into_owned())
            .or_default()
            .insert(out_png.clone());
        return Some(out_png);
    }

    None
}

pub fn render_image_png(img_path: &Path) -> Option<PathBuf> {
    let mt = mtime_ns(img_path)?;
    let ext = img_path
        .extension()
        .map(|s| format!(".{}", s.to_string_lossy().to_lowercase()))
        .unwrap_or_default();
    if ext == ".png" {
        return Some(img_path.to_path_buf());
    }

    let cache = ensure_cache_dir();
    let digest = sha1_hex16(&format!("{}|{}", img_path.display(), mt));
    let out_png = cache.join(format!("img_{}.png", digest));
    if out_png.is_file() && fs::metadata(&out_png).map(|m| m.len() > 0).unwrap_or(false) {
        return Some(out_png);
    }

    if matches!(
        ext.as_str(),
        ".jpg" | ".jpeg" | ".gif" | ".bmp" | ".tiff" | ".heic"
    ) {
        let mut sips_cmd = Command::new(sips_bin());
        sips_cmd
            .env("PATH", enriched_path())
            .args(["-s", "format", "png"])
            .arg(img_path)
            .arg("--out")
            .arg(&out_png);
        let ok = run_command_timeout(&mut sips_cmd, Duration::from_secs(8))
            .map(|o| o.status.success())
            .unwrap_or(false);
        if ok && out_png.is_file() && fs::metadata(&out_png).map(|m| m.len() > 0).unwrap_or(false) {
            return Some(out_png);
        }
    }

    if ql_thumb_to_png(img_path, &out_png) {
        return Some(out_png);
    }
    None
}

pub fn read_audio_preview(audio_path: &Path) -> (Vec<String>, Option<PathBuf>) {
    let path_env = enriched_path();
    let ffprobe = resolve_bin("ffprobe", &["/opt/homebrew/bin/ffprobe"]);
    let ffmpeg = resolve_bin("ffmpeg", &["/opt/homebrew/bin/ffmpeg"]);

    let mut lines: Vec<String> = Vec::new();
    let mut cmd = Command::new(&ffprobe);
    cmd.env("PATH", &path_env).args([
        "-v",
        "quiet",
        "-print_format",
        "json",
        "-show_format",
        "-show_streams",
    ]);
    cmd.arg(audio_path);

    let mut has_cover_stream = false;
    if let Ok(out) = run_command_timeout(&mut cmd, Duration::from_secs(4)) {
        if out.status.success() {
            if let Ok(val) = serde_json::from_slice::<serde_json::Value>(&out.stdout) {
                let fmt = val.get("format");
                let tags = fmt.and_then(|f| f.get("tags"));

                let get_tag = |k: &str| -> Option<String> {
                    let obj = tags?.as_object()?;
                    for (tk, tv) in obj {
                        if tk.eq_ignore_ascii_case(k) {
                            let s = tv.as_str()?.trim();
                            if !s.is_empty() {
                                return Some(s.to_string());
                            }
                        }
                    }
                    None
                };

                if let Some(t) = get_tag("title") {
                    lines.push(format!("{}{}♪ {}{}", BOLD, fg(FG_PRIMARY), t, RESET));
                }
                if let Some(a) = get_tag("artist") {
                    lines.push(format!("{}Artista: {}{}{}", fg(FG_MUTED), fg(FG_PRIMARY), a, RESET));
                }
                if let Some(al) = get_tag("album") {
                    lines.push(format!("{}Álbum:   {}{}{}", fg(FG_MUTED), fg(FG_PRIMARY), al, RESET));
                }
                if !lines.is_empty() {
                    lines.push(String::new());
                }

                if let Some(dur_s) = fmt
                    .and_then(|f| f.get("duration"))
                    .and_then(|d| d.as_str())
                    .and_then(|s| s.parse::<f64>().ok())
                {
                    let total = dur_s.round() as u64;
                    let m = total / 60;
                    let r = total % 60;
                    lines.push(format!("{}Duración:   {}:{:02}{}", fg(FG_SECONDARY), m, r, RESET));
                }

                if let Some(br) = fmt
                    .and_then(|f| f.get("bit_rate"))
                    .and_then(|b| b.as_str())
                    .and_then(|s| s.parse::<u64>().ok())
                {
                    lines.push(format!("{}Bitrate:    {} kbps{}", fg(FG_SECONDARY), br / 1000, RESET));
                }

                if let Some(streams) = val.get("streams").and_then(|s| s.as_array()) {
                    for st in streams {
                        let ctype = st.get("codec_type").and_then(|v| v.as_str()).unwrap_or("");
                        if ctype == "audio" {
                            let codec = st
                                .get("codec_name")
                                .and_then(|v| v.as_str())
                                .unwrap_or("")
                                .to_uppercase();
                            let sr = st
                                .get("sample_rate")
                                .and_then(|v| v.as_str())
                                .unwrap_or("");
                            let ch = st.get("channels").and_then(|v| v.as_u64()).unwrap_or(0);
                            if !codec.is_empty() {
                                lines.push(format!("{}Códec:      {}{}", fg(FG_SECONDARY), codec, RESET));
                            }
                            if !sr.is_empty() {
                                let khz = sr.parse::<f64>().map(|v| format!("{:.1} kHz", v / 1000.0)).unwrap_or_else(|_| sr.to_string());
                                lines.push(format!("{}Frecuencia: {}{}", fg(FG_SECONDARY), khz, RESET));
                            }
                            if ch > 0 {
                                let ch_lbl = if ch == 2 { "Estéreo (2)" } else if ch == 1 { "Mono (1)" } else { "Multi" };
                                lines.push(format!("{}Canales:    {}{}", fg(FG_SECONDARY), ch_lbl, RESET));
                            }
                        } else if ctype == "video" {
                            has_cover_stream = true;
                        }
                    }
                }
            }
        }
    }

    if lines.is_empty() {
        lines.push(format!("{}Archivo de audio{}", fg(FG_SECONDARY), RESET));
    }
    lines.push(String::new());
    lines.push(format!(
        "{}Enter: reproducir en Sequoia Orb{}",
        fg(ACCENT_CLEAN),
        RESET
    ));

    let mut cover_path = None;
    if in_kitty() && has_cover_stream {
        if let Some(mt) = mtime_ns(audio_path) {
            let cache = ensure_cache_dir();
            let digest = sha1_hex16(&format!("art|{}|{}", audio_path.display(), mt));
            let out_png = cache.join(format!("art_{}.png", digest));
            if out_png.is_file() && fs::metadata(&out_png).map(|m| m.len() > 0).unwrap_or(false) {
                cover_path = Some(out_png);
            } else {
                let mut fcmd = Command::new(&ffmpeg);
                fcmd.env("PATH", &path_env).args([
                    "-y",
                    "-hide_banner",
                    "-loglevel",
                    "error",
                    "-i",
                ]);
                fcmd.arg(audio_path).args([
                    "-an",
                    "-vcodec",
                    "png",
                    "-frames:v",
                    "1",
                ]);
                fcmd.arg(&out_png);
                let ok = run_command_timeout(&mut fcmd, Duration::from_secs(4))
                    .map(|o| o.status.success())
                    .unwrap_or(false);
                if ok && out_png.is_file() && fs::metadata(&out_png).map(|m| m.len() > 0).unwrap_or(false) {
                    cover_path = Some(out_png);
                }
            }
        }
    }

    (lines, cover_path)
}

// ── Live LaTeX compiler ─────────────────────────────────────────────────────
pub fn sibling_pdf(tex_path: &Path) -> PathBuf {
    tex_path.with_extension("pdf")
}

pub fn is_pdf_stale(tex_path: &Path) -> bool {
    let pdf = sibling_pdf(tex_path);
    let (Ok(tm), Ok(pm)) = (fs::metadata(tex_path), fs::metadata(&pdf)) else {
        return true;
    };
    tm.mtime() > pm.mtime() || (tm.mtime() == pm.mtime() && tm.mtime_nsec() > pm.mtime_nsec())
}

#[derive(Debug, Clone)]
pub struct LatexResult {
    pub ok: bool,
    #[allow(dead_code)]
    pub pdf_path: Option<PathBuf>,
    pub elapsed: f64,
    pub errors: Vec<String>,
    pub log_tail: Vec<String>,
}

pub fn compile_latex(tex_path: &Path) -> LatexResult {
    let path_env = enriched_path();
    let t0 = Instant::now();
    let latexmk = resolve_bin("latexmk", &["/Library/TeX/texbin/latexmk"]);
    let pdflatex = resolve_bin("pdflatex", &["/Library/TeX/texbin/pdflatex"]);

    let has_latexmk = Path::new(&latexmk).is_file();
    let has_pdflatex = Path::new(&pdflatex).is_file();
    let Some(fname) = tex_path.file_name() else {
        return LatexResult {
            ok: false,
            pdf_path: None,
            elapsed: 0.0,
            errors: vec!["Ruta .tex inválida".to_string()],
            log_tail: vec![],
        };
    };

    let mut cmd = if has_latexmk {
        let mut c = Command::new(&latexmk);
        c.args([
            "-pdf",
            "-interaction=nonstopmode",
            "-halt-on-error",
            "-file-line-error",
        ]);
        c
    } else if has_pdflatex {
        let mut c = Command::new(&pdflatex);
        c.args([
            "-interaction=nonstopmode",
            "-halt-on-error",
            "-file-line-error",
        ]);
        c
    } else {
        return LatexResult {
            ok: false,
            pdf_path: None,
            elapsed: 0.0,
            errors: vec!["No se encontró latexmk ni pdflatex en PATH".to_string()],
            log_tail: vec![],
        };
    };

    if let Some(parent) = tex_path.parent() {
        cmd.current_dir(parent);
    }
    cmd.arg(fname).env("PATH", path_env);
    let out = match run_command_timeout(&mut cmd, Duration::from_secs(45)) {
        Ok(o) => o,
        Err(e) => {
            return LatexResult {
                ok: false,
                pdf_path: None,
                elapsed: t0.elapsed().as_secs_f64(),
                errors: vec![format!("Error ejecutando LaTeX: {}", e)],
                log_tail: vec![],
            };
        }
    };

    let elapsed = t0.elapsed().as_secs_f64();
    let combined = format!(
        "{}\n{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    let line_err_re = Regex::new(r":\d+:\s").unwrap();
    let mut errors = Vec::new();
    let mut non_empty = Vec::new();
    for ln in combined.lines() {
        let s = ln.trim();
        if s.is_empty() {
            continue;
        }
        non_empty.push(ln.trim_end().to_string());
        if s.starts_with('!')
            || line_err_re.is_match(s)
            || s.starts_with("l.")
            || s.contains("LaTeX Error:")
            || s.contains("Undefined control sequence")
            || s.contains("Emergency stop")
        {
            errors.push(s.to_string());
        }
    }

    let pdf = sibling_pdf(tex_path);
    let ok = out.status.success() && pdf.is_file();
    if ok {
        invalidate_pdf_cache(&pdf);
    }
    errors.truncate(18);
    let tail_start = non_empty.len().saturating_sub(14);
    LatexResult {
        ok,
        pdf_path: if pdf.is_file() { Some(pdf) } else { None },
        elapsed,
        errors,
        log_tail: non_empty[tail_start..].to_vec(),
    }
}

// ── Text / Code & Directory previews ────────────────────────────────────────
static TEX_CMD_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(\\[A-Za-z@]+)").unwrap());
static IDENT_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\b([A-Za-z_][A-Za-z0-9_]*)\b").unwrap());

const CODE_KW: &[&str] = &[
    "def", "class", "return", "import", "from", "as", "if", "elif", "else", "for", "while", "in",
    "not", "and", "or", "try", "except", "finally", "with", "True", "False", "None", "async",
    "await", "lambda", "yield", "pass", "break", "continue", "function", "local", "const", "let",
    "var", "export", "fn", "pub", "struct", "end",
];

fn tint_code_line(line: &str, ext: &str) -> String {
    let stripped = line.trim_start();
    if is_tex_ext(ext) {
        if stripped.starts_with('%') {
            return format!("{}{}{}", fg(FG_FAINT), line, RESET);
        }
        let col = fg(ACCENT_AHEAD);
        return TEX_CMD_RE
            .replace_all(line, |caps: &regex::Captures| {
                format!("{}{}{}", col, &caps[1], RESET)
            })
            .into_owned();
    }
    if ext == ".py" && stripped.starts_with('#') {
        return format!("{}{}{}", fg(FG_FAINT), line, RESET);
    }
    if matches!(ext, ".sh" | ".bash" | ".zsh" | ".toml" | ".yaml" | ".yml" | ".conf")
        && stripped.starts_with('#')
    {
        return format!("{}{}{}", fg(FG_FAINT), line, RESET);
    }
    if matches!(
        ext,
        ".js" | ".jsx" | ".ts" | ".tsx" | ".c" | ".cpp" | ".h" | ".rs" | ".go" | ".swift"
    ) && stripped.starts_with("//")
    {
        return format!("{}{}{}", fg(FG_FAINT), line, RESET);
    }
    if ext == ".lua" && stripped.starts_with("--") {
        return format!("{}{}{}", fg(FG_FAINT), line, RESET);
    }
    if matches!(ext, ".md" | ".markdown") && stripped.starts_with('#') {
        return format!("{}{}{}{}", BOLD, fg(FG_PRIMARY), line, RESET);
    }
    if is_code_ext(ext) {
        let col = fg(ACCENT_AHEAD);
        return IDENT_RE
            .replace_all(line, |caps: &regex::Captures| {
                let word = &caps[1];
                if CODE_KW.contains(&word) {
                    format!("{}{}{}", col, word, RESET)
                } else {
                    word.to_string()
                }
            })
            .into_owned();
    }
    format!("{}{}{}", fg(FG_PRIMARY), line, RESET)
}

pub fn read_text_preview(path: &Path, max_lines: usize) -> (Vec<String>, bool) {
    let mut fh = match fs::File::open(path) {
        Ok(f) => f,
        Err(e) => {
            return (
                vec![format!("{}No se pudo leer: {}{}", fg(ACCENT_ERR), e, RESET)],
                false,
            )
        }
    };
    let mut buf = vec![0u8; 65536];
    let n = match fh.read(&mut buf) {
        Ok(n) => n,
        Err(e) => {
            return (
                vec![format!("{}No se pudo leer: {}{}", fg(ACCENT_ERR), e, RESET)],
                false,
            )
        }
    };
    buf.truncate(n);
    let check_len = buf.len().min(2048);
    if buf[..check_len].contains(&0) {
        return (Vec::new(), true);
    }

    let text = String::from_utf8_lossy(&buf).replace('\t', "    ");
    let ext = path
        .extension()
        .map(|s| format!(".{}", s.to_string_lossy().to_lowercase()))
        .unwrap_or_default();
    let faint = fg(FG_FAINT);
    let mut out = Vec::new();
    for (idx, ln) in text.lines().take(max_lines).enumerate() {
        let clean = ln.replace('\r', "");
        let tinted = tint_code_line(&clean, &ext);
        out.push(format!("{}{:3} {}{}", faint, idx + 1, RESET, tinted));
    }
    if out.is_empty() {
        out.push(format!("{}(Archivo vacío){}", fg(FG_MUTED), RESET));
    }
    (out, false)
}

pub fn build_dir_preview(
    path: &Path,
    git_info: Option<&GitInfo>,
    show_hidden: bool,
) -> Vec<String> {
    let mut lines = Vec::new();
    let mut dirs_count = 0usize;
    let mut files_count = 0usize;
    let mut tex_count = 0usize;
    let mut pdf_count = 0usize;
    let mut entries: Vec<(bool, String, PathBuf, u64)> = Vec::new();

    let rd = match fs::read_dir(path) {
        Ok(r) => r,
        Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => {
            return vec![format!(
                "{}Sin permisos para leer esta carpeta{}",
                fg(ACCENT_ERR),
                RESET
            )];
        }
        Err(e) => {
            return vec![format!("{}Error: {}{}", fg(ACCENT_ERR), e, RESET)];
        }
    };

    for de in rd.flatten() {
        let name = de.file_name().to_string_lossy().into_owned();
        if !show_hidden && name.starts_with('.') {
            continue;
        }
        let p = de.path();
        let meta = fs::metadata(&p);
        let (is_d, sz) = match meta {
            Ok(m) => {
                let d = m.is_dir();
                (d, if d { 0 } else { m.len() })
            }
            Err(_) => (false, 0),
        };
        if is_d {
            dirs_count += 1;
        } else {
            files_count += 1;
            let ext = p
                .extension()
                .map(|s| format!(".{}", s.to_string_lossy().to_lowercase()))
                .unwrap_or_default();
            if is_tex_ext(&ext) {
                tex_count += 1;
            } else if is_pdf_ext(&ext) {
                pdf_count += 1;
            }
        }
        entries.push((is_d, name, p, sz));
    }

    let mut summary = format!("{} carpetas · {} archivos", dirs_count, files_count);
    if tex_count > 0 || pdf_count > 0 {
        let mut extra = Vec::new();
        if tex_count > 0 {
            extra.push(format!("{} .tex", tex_count));
        }
        if pdf_count > 0 {
            extra.push(format!("{} .pdf", pdf_count));
        }
        summary.push_str(&format!(" · {}", extra.join(", ")));
    }
    lines.push(format!("{}{}{}", fg(FG_MUTED), summary, RESET));

    if let Some(gi) = git_info.filter(|g| g.is_repo) {
        lines.push(String::new());
        let status_col = gi.badge_color();
        let rem = if gi.remote.is_empty() {
            String::new()
        } else {
            format!(" → {}", gi.remote)
        };
        lines.push(format!(
            "{}{}\u{f1d3} Git{}  {}{}{}{}",
            BOLD,
            fg(FG_PRIMARY),
            RESET,
            fg(status_col),
            gi.branch,
            rem,
            RESET
        ));
        if gi.dirty > 0 {
            let mut s = format!("{}● {} cambio(s)", fg(ACCENT_DIRTY), gi.dirty);
            if gi.ahead > 0 {
                s.push_str(&format!(" · ↑{}", gi.ahead));
            }
            if gi.behind > 0 {
                s.push_str(&format!(" · ↓{}", gi.behind));
            }
            s.push_str(&format!(
                "{}  {}(P: push · g: lazygit){}",
                RESET,
                fg(FG_FAINT),
                RESET
            ));
            lines.push(s);
            for st_ln in gi.short_status.iter().take(6) {
                lines.push(format!("  {}{}{}", fg(ACCENT_DIRTY), st_ln, RESET));
            }
            if gi.short_status.len() > 6 {
                lines.push(format!(
                    "  {}… y {} más{}",
                    fg(FG_FAINT),
                    gi.short_status.len() - 6,
                    RESET
                ));
            }
        } else {
            let up_note = if gi.ahead > 0 {
                format!(" · ↑{} sin subir", gi.ahead)
            } else {
                String::new()
            };
            lines.push(format!(
                "{}✓ Árbol limpio{}{}{}{}",
                fg(ACCENT_CLEAN),
                RESET,
                fg(ACCENT_AHEAD),
                up_note,
                RESET
            ));
        }
        if !gi.recent_commits.is_empty() {
            lines.push(format!("{}Últimos commits:{}", fg(FG_MUTED), RESET));
            for cm in gi.recent_commits.iter().take(3) {
                lines.push(format!("  {}{}{}", fg(FG_SECONDARY), cm, RESET));
            }
        }
    }

    lines.push(String::new());
    lines.push(format!("{}{}Contenido{}", BOLD, fg(FG_SECONDARY), RESET));
    entries.sort_by(|a, b| {
        (!a.0)
            .cmp(&(!b.0))
            .then_with(|| a.1.to_lowercase().cmp(&b.1.to_lowercase()))
    });
    for (is_d, name, p, sz) in entries.iter().take(18) {
        let is_g = *is_d && p.join(".git").exists();
        let (glyph, col) = icon_for_entry(p, *is_d, is_g, false);
        let meta = if *is_d {
            String::new()
        } else {
            format!("  {}{}{}", fg(FG_FAINT), format_size(*sz), RESET)
        };
        let name_col = if *is_d { FG_PRIMARY } else { FG_SECONDARY };
        lines.push(format!(
            "  {}{}{} {}{}{}{}",
            fg(col),
            glyph,
            RESET,
            fg(name_col),
            name,
            RESET,
            meta
        ));
    }
    if entries.len() > 18 {
        lines.push(format!(
            "  {}… y {} elementos más{}",
            fg(FG_FAINT),
            entries.len() - 18,
            RESET
        ));
    }
    if entries.is_empty() {
        lines.push(format!("  {}(Carpeta vacía){}", fg(FG_FAINT), RESET));
    }
    lines
}
