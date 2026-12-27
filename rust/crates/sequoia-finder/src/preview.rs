use crate::git_ops::GitInfo;
use crate::theme::{
    bg, display_width, fg, format_size, icon_for_entry, pad_vis, truncate_vis, ACCENT_AHEAD,
    ACCENT_CLEAN, ACCENT_DIRTY, ACCENT_ERR, BG_CARD_ALT, BOLD, BORDER_SUBTLE, FG_FAINT, FG_MUTED,
    FG_PRIMARY, FG_SECONDARY, RESET,
};

const ITALIC: &str = "\x1b[3m";
const UNDERLINE: &str = "\x1b[4m";
const STRIKE: &str = "\x1b[9m";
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

pub fn is_md_ext(ext: &str) -> bool {
    matches!(ext, ".md" | ".markdown")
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

// ── Native ANSI Markdown renderer (no PDF compilation) ─────────────────────
static HTML_TAG_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"</?[A-Za-z][^>]*>").unwrap());
static TABLE_SEP_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^\|?\s*:?-{3,}:?\s*(\|\s*:?-{3,}:?\s*)*\|?\s*$").unwrap()
});
static FRAC_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\\frac\{([^{}]+)\}\{([^{}]+)\}").unwrap());
static MATHBB_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\\mathbb\{([A-Z])\}").unwrap());
static ORDERED_LIST_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(\s*)(\d+)\.\s+(.*)$").unwrap());
static CALLOUT_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\[!(NOTE|TIP|IMPORTANT|WARNING|CAUTION)\]\s*(.*)$").unwrap());

fn lang_to_ext(lang: &str) -> &'static str {
    match lang.trim().to_ascii_lowercase().as_str() {
        "rust" | "rs" => ".rs",
        "python" | "py" => ".py",
        "javascript" | "js" | "mjs" | "cjs" => ".js",
        "jsx" => ".jsx",
        "typescript" | "ts" => ".ts",
        "tsx" => ".tsx",
        "lua" => ".lua",
        "sh" | "bash" | "shell" => ".sh",
        "zsh" => ".zsh",
        "c" => ".c",
        "cpp" | "c++" | "cc" => ".cpp",
        "go" | "golang" => ".go",
        "swift" => ".swift",
        "sql" => ".sql",
        "toml" => ".toml",
        "yaml" | "yml" => ".yaml",
        "html" | "xml" => ".html",
        "css" => ".css",
        "scss" => ".scss",
        "tex" | "latex" => ".tex",
        "typst" | "typ" => ".typ",
        _ => "",
    }
}

fn pretty_tex_math(expr: &str) -> String {
    let mut s = expr.to_string();
    s = FRAC_RE.replace_all(&s, "($1)/($2)").into_owned();
    s = MATHBB_RE
        .replace_all(&s, |caps: &regex::Captures| {
            match &caps[1] {
                "R" => "ℝ",
                "N" => "ℕ",
                "Z" => "ℤ",
                "Q" => "ℚ",
                "C" => "ℂ",
                other => other,
            }
            .to_string()
        })
        .into_owned();

    const REPLACEMENTS: &[(&str, &str)] = &[
        ("\\Leftrightarrow", "⇔"),
        ("\\leftrightarrow", "↔"),
        ("\\Rightarrow", "⇒"),
        ("\\rightarrow", "→"),
        ("\\leftarrow", "←"),
        ("\\subseteq", "⊆"),
        ("\\subset", "⊂"),
        ("\\approx", "≈"),
        ("\\forall", "∀"),
        ("\\exists", "∃"),
        ("\\partial", "∂"),
        ("\\lambda", "λ"),
        ("\\Lambda", "Λ"),
        ("\\infty", "∞"),
        ("\\nabla", "∇"),
        ("\\notin", "∉"),
        ("\\equiv", "≡"),
        ("\\times", "×"),
        ("\\alpha", "α"),
        ("\\gamma", "γ"),
        ("\\Gamma", "Γ"),
        ("\\delta", "δ"),
        ("\\Delta", "Δ"),
        ("\\theta", "θ"),
        ("\\Theta", "Θ"),
        ("\\sigma", "σ"),
        ("\\Sigma", "Σ"),
        ("\\omega", "ω"),
        ("\\Omega", "Ω"),
        ("\\kappa", "κ"),
        ("\\epsilon", "ε"),
        ("\\varepsilon", "ε"),
        ("\\varphi", "φ"),
        ("\\beta", "β"),
        ("\\zeta", "ζ"),
        ("\\sqrt", "√"),
        ("\\cdot", "·"),
        ("\\prod", "∏"),
        ("\\int", "∫"),
        ("\\sum", "∑"),
        ("\\leq", "≤"),
        ("\\geq", "≥"),
        ("\\neq", "≠"),
        ("\\cup", "∪"),
        ("\\cap", "∩"),
        ("\\phi", "φ"),
        ("\\Phi", "Φ"),
        ("\\psi", "ψ"),
        ("\\Psi", "Ψ"),
        ("\\rho", "ρ"),
        ("\\tau", "τ"),
        ("\\chi", "χ"),
        ("\\eta", "η"),
        ("\\xi", "ξ"),
        ("\\pi", "π"),
        ("\\Pi", "Π"),
        ("\\mu", "μ"),
        ("\\nu", "ν"),
        ("\\pm", "±"),
        ("\\le", "≤"),
        ("\\ge", "≥"),
        ("\\ne", "≠"),
        ("\\in", "∈"),
        ("\\to", "→"),
        ("\\,", " "),
        ("\\;", " "),
        ("\\!", ""),
        ("^2", "²"),
        ("^3", "³"),
        ("^n", "ⁿ"),
    ];
    for (from, to) in REPLACEMENTS {
        if s.contains(from) {
            s = s.replace(from, to);
        }
    }
    s
}

fn find_closing_delim(s: &str, delim: &str) -> Option<usize> {
    s.find(delim)
}

fn render_inline_md(text: &str, base_style: &str) -> String {
    let mut out = String::with_capacity(text.len() + 32);
    out.push_str(base_style);
    let mut rest = text;

    while !rest.is_empty() {
        // 1. Inline code: `...`
        if let Some(after) = rest.strip_prefix('`') {
            if let Some(end) = after.find('`') {
                let code = &after[..end];
                out.push_str(&format!(
                    "{}{} {} {}{}",
                    bg(BG_CARD_ALT),
                    fg(ACCENT_DIRTY),
                    code,
                    RESET,
                    base_style
                ));
                rest = &after[end + 1..];
                continue;
            }
        }

        // 2. Inline math: $...$ (skip $$ which is block math)
        if rest.starts_with('$') && !rest.starts_with("$$") {
            let after = &rest[1..];
            if let Some(end) = after.find('$') {
                let expr = &after[..end];
                let valid = !expr.is_empty()
                    && !expr.starts_with(' ')
                    && !expr.ends_with(' ')
                    && !expr.contains('\n');
                if valid {
                    out.push_str(&format!(
                        "{}{}{}{}{}",
                        fg(ACCENT_AHEAD),
                        ITALIC,
                        pretty_tex_math(expr),
                        RESET,
                        base_style
                    ));
                    rest = &after[end + 1..];
                    continue;
                }
            }
        }

        // 3. Images: ![alt](url)
        if let Some(after) = rest.strip_prefix("![") {
            if let Some(mid) = after.find("](") {
                let after_mid = &after[mid + 2..];
                if let Some(end) = after_mid.find(')') {
                    let alt = &after[..mid];
                    let label = if alt.is_empty() { "imagen" } else { alt };
                    out.push_str(&format!(
                        "{}🖼 {}{}{}",
                        fg(ACCENT_CLEAN),
                        label,
                        RESET,
                        base_style
                    ));
                    rest = &after_mid[end + 1..];
                    continue;
                }
            }
        }

        // 4. Obsidian wiki-links: [[target|alias]] or [[target]]
        if let Some(after) = rest.strip_prefix("[[") {
            if let Some(end) = after.find("]]") {
                let inner = &after[..end];
                let display = inner.split('|').next_back().unwrap_or(inner);
                out.push_str(&format!(
                    "{}{}{}{}{}",
                    UNDERLINE,
                    fg(ACCENT_AHEAD),
                    display,
                    RESET,
                    base_style
                ));
                rest = &after[end + 2..];
                continue;
            }
        }

        // 5. Links: [label](url)
        if let Some(after) = rest.strip_prefix('[') {
            if let Some(mid) = after.find("](") {
                let label = &after[..mid];
                if !label.contains('\n') && !label.contains('[') {
                    let after_mid = &after[mid + 2..];
                    if let Some(end) = after_mid.find(')') {
                        let clean_label = HTML_TAG_RE.replace_all(label, "");
                        out.push_str(&format!(
                            "{}{}{}{}{}",
                            UNDERLINE,
                            fg(ACCENT_AHEAD),
                            clean_label,
                            RESET,
                            base_style
                        ));
                        rest = &after_mid[end + 1..];
                        continue;
                    }
                }
            }
        }

        // 6. Bold + Italic: ***...***
        if let Some(after) = rest.strip_prefix("***") {
            if let Some(end) = find_closing_delim(after, "***") {
                let inner = &after[..end];
                if !inner.is_empty() && !inner.starts_with(' ') {
                    let rendered =
                        render_inline_md(inner, &format!("{}{}{}{}", base_style, BOLD, ITALIC, fg(FG_PRIMARY)));
                    out.push_str(&rendered);
                    out.push_str(RESET);
                    out.push_str(base_style);
                    rest = &after[end + 3..];
                    continue;
                }
            }
        }

        // 7. Bold: **...** or __...__
        if let Some(after) = rest.strip_prefix("**") {
            if let Some(end) = find_closing_delim(after, "**") {
                let inner = &after[..end];
                if !inner.is_empty() && !inner.starts_with(' ') {
                    let bs = format!("{}{}", BOLD, fg(FG_PRIMARY));
                    out.push_str(&render_inline_md(inner, &bs));
                    out.push_str(RESET);
                    out.push_str(base_style);
                    rest = &after[end + 2..];
                    continue;
                }
            }
        }
        if let Some(after) = rest.strip_prefix("__") {
            if let Some(end) = find_closing_delim(after, "__") {
                let inner = &after[..end];
                if !inner.is_empty() && !inner.starts_with(' ') {
                    let bs = format!("{}{}", BOLD, fg(FG_PRIMARY));
                    out.push_str(&render_inline_md(inner, &bs));
                    out.push_str(RESET);
                    out.push_str(base_style);
                    rest = &after[end + 2..];
                    continue;
                }
            }
        }

        // 8. Strikethrough: ~~...~~
        if let Some(after) = rest.strip_prefix("~~") {
            if let Some(end) = find_closing_delim(after, "~~") {
                let inner = &after[..end];
                if !inner.is_empty() {
                    out.push_str(&format!(
                        "{}{}{}{}{}",
                        STRIKE,
                        fg(FG_FAINT),
                        inner,
                        RESET,
                        base_style
                    ));
                    rest = &after[end + 2..];
                    continue;
                }
            }
        }

        // 9. Italic: *...*
        if rest.starts_with('*') && !rest.starts_with("**") {
            let after = &rest[1..];
            if let Some(end) = after.find('*') {
                let inner = &after[..end];
                if !inner.is_empty() && !inner.starts_with(' ') && !inner.ends_with(' ') {
                    let is = format!("{}{}", base_style, ITALIC);
                    out.push_str(&render_inline_md(inner, &is));
                    out.push_str(RESET);
                    out.push_str(base_style);
                    rest = &after[end + 1..];
                    continue;
                }
            }
        }

        // 10. Common inline HTML tags
        if rest.starts_with('<') {
            if let Some(gt) = rest.find('>') {
                let tag = &rest[1..gt];
                let tag_low = tag.trim().to_ascii_lowercase();
                if matches!(tag_low.as_str(), "i" | "em") {
                    if let Some(close_rel) = rest[gt + 1..].to_ascii_lowercase().find(if tag_low == "i" { "</i>" } else { "</em>" }) {
                        let inner = &rest[gt + 1..gt + 1 + close_rel];
                        let is = format!("{}{}", base_style, ITALIC);
                        out.push_str(&render_inline_md(inner, &is));
                        out.push_str(RESET);
                        out.push_str(base_style);
                        let close_len = if tag_low == "i" { 4 } else { 5 };
                        rest = &rest[gt + 1 + close_rel + close_len..];
                        continue;
                    }
                } else if matches!(tag_low.as_str(), "b" | "strong") {
                    let close_tag = if tag_low == "b" { "</b>" } else { "</strong>" };
                    if let Some(close_rel) = rest[gt + 1..].to_ascii_lowercase().find(close_tag) {
                        let inner = &rest[gt + 1..gt + 1 + close_rel];
                        let bs = format!("{}{}", BOLD, fg(FG_PRIMARY));
                        out.push_str(&render_inline_md(inner, &bs));
                        out.push_str(RESET);
                        out.push_str(base_style);
                        rest = &rest[gt + 1 + close_rel + close_tag.len()..];
                        continue;
                    }
                } else if tag_low == "code" {
                    if let Some(close_rel) = rest[gt + 1..].to_ascii_lowercase().find("</code>") {
                        let inner = &rest[gt + 1..gt + 1 + close_rel];
                        out.push_str(&format!(
                            "{}{} {} {}{}",
                            bg(BG_CARD_ALT),
                            fg(ACCENT_DIRTY),
                            inner,
                            RESET,
                            base_style
                        ));
                        rest = &rest[gt + 1 + close_rel + 7..];
                        continue;
                    }
                } else if tag_low == "br" || tag_low == "br/" || tag_low == "br /" {
                    out.push(' ');
                    rest = &rest[gt + 1..];
                    continue;
                } else if tag_low.starts_with('/')
                    || tag_low.starts_with("div")
                    || tag_low.starts_with("p ")
                    || tag_low == "p"
                    || tag_low.starts_with("span")
                    || tag_low.starts_with("img")
                    || tag_low.starts_with("a ")
                    || tag_low.starts_with("!--")
                {
                    rest = &rest[gt + 1..];
                    continue;
                }
            }
        }

        // Default: consume one UTF-8 char
        let ch = rest.chars().next().unwrap();
        out.push(ch);
        rest = &rest[ch.len_utf8()..];
    }

    out.push_str(RESET);
    out
}

fn sgr_len(s: &str) -> usize {
    let b = s.as_bytes();
    if b.len() >= 2 && b[0] == 0x1b && b[1] == b'[' {
        let mut i = 2;
        while i < b.len() {
            if b[i].is_ascii_alphabetic() {
                return i + 1;
            }
            if !(b[i].is_ascii_digit() || b[i] == b';' || b[i] == b'?') {
                return 0;
            }
            i += 1;
        }
    }
    0
}

fn tokenize_ansi_words(styled: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut cur = String::new();
    let mut active_sgr = String::new();
    let mut i = 0usize;
    let bytes = styled.as_bytes();

    while i < bytes.len() {
        if bytes[i] == 0x1b {
            let skip = sgr_len(&styled[i..]);
            if skip > 0 {
                let seq = &styled[i..i + skip];
                if seq == RESET {
                    active_sgr.clear();
                } else {
                    active_sgr.push_str(seq);
                }
                cur.push_str(seq);
                i += skip;
                continue;
            }
        }
        let ch = styled[i..].chars().next().unwrap();
        let clen = ch.len_utf8();
        if ch.is_whitespace() {
            if !cur.is_empty() && display_width(&cur) > 0 {
                if !active_sgr.is_empty() {
                    cur.push_str(RESET);
                }
                words.push(cur);
                cur = active_sgr.clone();
            }
            i += clen;
            continue;
        }
        cur.push(ch);
        i += clen;
    }
    if !cur.is_empty() && display_width(&cur) > 0 {
        if !active_sgr.is_empty() {
            cur.push_str(RESET);
        }
        words.push(cur);
    }
    words
}

fn wrap_ansi_lines(styled: &str, max_w: usize, first_prefix: &str, cont_prefix: &str) -> Vec<String> {
    let fp_w = display_width(first_prefix);
    let cp_w = display_width(cont_prefix);
    let first_avail = max_w.saturating_sub(fp_w).max(8);
    let cont_avail = max_w.saturating_sub(cp_w).max(8);

    let words = tokenize_ansi_words(styled);
    if words.is_empty() {
        return vec![format!("{}{}", first_prefix, RESET)];
    }

    let mut out = Vec::new();
    let mut line = String::from(first_prefix);
    let mut line_w = 0usize;
    let mut avail = first_avail;

    for word in words {
        let ww = display_width(&word);
        if line_w == 0 {
            if ww > avail {
                line.push_str(&truncate_vis(&word, avail));
                line_w = avail;
            } else {
                line.push_str(&word);
                line_w = ww;
            }
        } else if line_w + 1 + ww <= avail {
            line.push(' ');
            line.push_str(&word);
            line_w += 1 + ww;
        } else {
            line.push_str(RESET);
            out.push(line);
            line = String::from(cont_prefix);
            avail = cont_avail;
            if ww > avail {
                line.push_str(&truncate_vis(&word, avail));
                line_w = avail;
            } else {
                line.push_str(&word);
                line_w = ww;
            }
        }
    }
    line.push_str(RESET);
    out.push(line);
    out
}

fn parse_table_row(line: &str) -> Vec<String> {
    let trimmed = line.trim().trim_start_matches('|').trim_end_matches('|');
    trimmed
        .split('|')
        .map(|cell| cell.trim().to_string())
        .collect()
}

fn render_table(rows: &[Vec<String>], max_w: usize) -> Vec<String> {
    if rows.is_empty() {
        return Vec::new();
    }
    let ncols = rows.iter().map(|r| r.len()).max().unwrap_or(1).max(1);
    let mut col_w = vec![3usize; ncols];
    for row in rows {
        for (i, cell) in row.iter().enumerate() {
            let plain = render_inline_md(cell, "");
            let w = display_width(&plain).max(3);
            if w > col_w[i] {
                col_w[i] = w;
            }
        }
    }
    let overhead = ncols * 3 + 1; // "│ " + " " per col + trailing "│"
    let avail = max_w.saturating_sub(overhead).max(ncols * 3);
    let total_col: usize = col_w.iter().sum();
    if total_col > avail {
        let scale = avail as f64 / total_col as f64;
        for w in &mut col_w {
            *w = ((*w as f64 * scale).floor() as usize).max(3);
        }
        let mut sum: usize = col_w.iter().sum();
        while sum > avail {
            if let Some(max_c) = col_w.iter_mut().max() {
                if *max_c > 3 {
                    *max_c -= 1;
                    sum -= 1;
                } else {
                    break;
                }
            }
        }
    }

    let bcol = fg(BORDER_SUBTLE);
    let build_border = |left: &str, mid: &str, right: &str| -> String {
        let mut s = format!("{}{}", bcol, left);
        for (i, &w) in col_w.iter().enumerate() {
            if i > 0 {
                s.push_str(mid);
            }
            s.push_str(&"─".repeat(w + 2));
        }
        s.push_str(right);
        s.push_str(RESET);
        s
    };

    let mut out = Vec::new();
    out.push(build_border("┌", "┬", "┐"));
    for (ri, row) in rows.iter().enumerate() {
        let mut line = String::new();
        for (ci, &w) in col_w.iter().enumerate() {
            let cell = row.get(ci).map(|s| s.as_str()).unwrap_or("");
            let style = if ri == 0 {
                format!("{}{}", BOLD, fg(FG_PRIMARY))
            } else {
                fg(FG_SECONDARY)
            };
            let rendered = render_inline_md(cell, &style);
            line.push_str(&format!("{}│{} {} ", bcol, RESET, pad_vis(&rendered, w)));
        }
        line.push_str(&format!("{}│{}", bcol, RESET));
        out.push(line);
        if ri == 0 && rows.len() > 1 {
            out.push(build_border("├", "┼", "┤"));
        }
    }
    out.push(build_border("└", "┴", "┘"));
    out
}

pub fn render_markdown_preview(path: &Path, width: usize, max_lines: usize) -> (Vec<String>, bool) {
    let mut fh = match fs::File::open(path) {
        Ok(f) => f,
        Err(e) => {
            return (
                vec![format!("{}No se pudo leer: {}{}", fg(ACCENT_ERR), e, RESET)],
                false,
            )
        }
    };
    let mut buf = vec![0u8; 131_072];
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
    if buf[..buf.len().min(2048)].contains(&0) {
        return (Vec::new(), true);
    }

    let text = String::from_utf8_lossy(&buf)
        .replace("\r\n", "\n")
        .replace('\r', "\n")
        .replace('\t', "    ");
    let raw_lines: Vec<&str> = text.lines().collect();
    let w = width.max(20);
    let mut out: Vec<String> = Vec::new();
    let mut i = 0usize;

    // 1. Optional YAML frontmatter (compact pill summary)
    if raw_lines.first().map(|l| l.trim()) == Some("---") {
        if let Some(end_off) = raw_lines[1..raw_lines.len().min(32)]
            .iter()
            .position(|l| l.trim() == "---" || l.trim() == "...")
        {
            let mut pills = Vec::new();
            for fm_line in &raw_lines[1..=end_off] {
                if let Some((k, v)) = fm_line.split_once(':') {
                    let key = k.trim().to_ascii_lowercase();
                    let val = v.trim().trim_matches('"').trim_matches('\'');
                    if !val.is_empty()
                        && matches!(
                            key.as_str(),
                            "title" | "titulo" | "date" | "fecha" | "tags" | "author" | "autor"
                        )
                    {
                        pills.push(val.to_string());
                    }
                }
            }
            if !pills.is_empty() {
                let pill_line = format!(
                    "{}◆ {}{}{}",
                    fg(ACCENT_AHEAD),
                    fg(FG_MUTED),
                    pills.join(" · "),
                    RESET
                );
                out.push(truncate_vis(&pill_line, w));
                out.push(format!("{}{}{}", fg(BORDER_SUBTLE), "─".repeat(w), RESET));
                out.push(String::new());
            }
            i = end_off + 2;
        }
    }

    let mut in_comment = false;

    while i < raw_lines.len() && out.len() < max_lines {
        let line = raw_lines[i];
        let trimmed = line.trim();

        // 2. HTML comments
        if in_comment {
            if trimmed.contains("-->") {
                in_comment = false;
            }
            i += 1;
            continue;
        }
        if trimmed.starts_with("<!--") {
            if !trimmed.contains("-->") {
                in_comment = true;
            }
            i += 1;
            continue;
        }

        // 3. Fenced code blocks
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            let fence = &trimmed[..3];
            let lang = trimmed[3..].trim().split_whitespace().next().unwrap_or("");
            let code_ext = lang_to_ext(lang);
            let hdr_label = if lang.is_empty() { "code" } else { lang };
            let dashes = w.saturating_sub(hdr_label.len() + 4).max(2);
            out.push(format!(
                "{}╭─ {}{}{}{} {}{}",
                fg(BORDER_SUBTLE),
                fg(ACCENT_AHEAD),
                hdr_label,
                RESET,
                fg(BORDER_SUBTLE),
                "─".repeat(dashes),
                RESET
            ));
            i += 1;
            while i < raw_lines.len() && out.len() < max_lines {
                if raw_lines[i].trim().starts_with(fence) {
                    i += 1;
                    break;
                }
                let tinted = tint_code_line(raw_lines[i], code_ext);
                out.push(format!(
                    "{}│{} {}",
                    fg(BORDER_SUBTLE),
                    RESET,
                    truncate_vis(&tinted, w.saturating_sub(2).max(4))
                ));
                i += 1;
            }
            out.push(format!(
                "{}╰{}{}",
                fg(BORDER_SUBTLE),
                "─".repeat(w.saturating_sub(1).max(2)),
                RESET
            ));
            continue;
        }

        // 4. Display math blocks: $$ ... $$
        if trimmed.starts_with("$$") {
            if trimmed.len() > 2 && trimmed.ends_with("$$") && trimmed != "$$" {
                let inner = trimmed[2..trimmed.len() - 2].trim();
                let math = pretty_tex_math(inner);
                out.push(format!(
                    "{}┃ {}{}{}{}",
                    fg(ACCENT_AHEAD),
                    ITALIC,
                    fg(FG_PRIMARY),
                    truncate_vis(&math, w.saturating_sub(2).max(4)),
                    RESET
                ));
                i += 1;
                continue;
            }
            i += 1;
            while i < raw_lines.len() && out.len() < max_lines {
                if raw_lines[i].trim().starts_with("$$") {
                    i += 1;
                    break;
                }
                let math = pretty_tex_math(raw_lines[i].trim());
                out.push(format!(
                    "{}┃ {}{}{}{}",
                    fg(ACCENT_AHEAD),
                    ITALIC,
                    fg(FG_PRIMARY),
                    truncate_vis(&math, w.saturating_sub(2).max(4)),
                    RESET
                ));
                i += 1;
            }
            continue;
        }

        // Blank lines (collapse consecutive blanks)
        if trimmed.is_empty() {
            if out.last().map(|l| !l.is_empty()).unwrap_or(false) {
                out.push(String::new());
            }
            i += 1;
            continue;
        }

        // 5. Headings
        let hashes = trimmed.bytes().take_while(|&b| b == b'#').count();
        if (1..=6).contains(&hashes) && trimmed.as_bytes().get(hashes) == Some(&b' ') {
            let heading_raw = trimmed[hashes + 1..].trim();
            if hashes <= 2 && out.last().map(|l| !l.is_empty()).unwrap_or(false) {
                out.push(String::new());
            }
            match hashes {
                1 => {
                    let styled = render_inline_md(heading_raw, &format!("{}{}", BOLD, fg(FG_PRIMARY)));
                    let rule_len = display_width(&styled).clamp(6, w);
                    out.push(truncate_vis(&styled, w));
                    out.push(format!(
                        "{}{}{}",
                        fg(ACCENT_AHEAD),
                        "━".repeat(rule_len),
                        RESET
                    ));
                }
                2 => {
                    let styled = render_inline_md(heading_raw, &format!("{}{}", BOLD, fg(ACCENT_AHEAD)));
                    let rule_len = display_width(&styled).clamp(6, w);
                    out.push(truncate_vis(&styled, w));
                    out.push(format!(
                        "{}{}{}",
                        fg(BORDER_SUBTLE),
                        "─".repeat(rule_len),
                        RESET
                    ));
                }
                3 => {
                    let styled = render_inline_md(heading_raw, &format!("{}{}", BOLD, fg(FG_PRIMARY)));
                    out.push(truncate_vis(
                        &format!("{}▸ {}{}", fg(ACCENT_AHEAD), styled, RESET),
                        w,
                    ));
                }
                _ => {
                    let styled = render_inline_md(heading_raw, &format!("{}{}", BOLD, fg(FG_SECONDARY)));
                    out.push(truncate_vis(
                        &format!("{}· {}{}", fg(FG_MUTED), styled, RESET),
                        w,
                    ));
                }
            }
            i += 1;
            continue;
        }

        // 6. Horizontal rules
        let is_hr = trimmed.len() >= 3
            && (trimmed.chars().all(|c| c == '-' || c == ' ') && trimmed.matches('-').count() >= 3
                || trimmed.chars().all(|c| c == '*' || c == ' ') && trimmed.matches('*').count() >= 3
                || trimmed.chars().all(|c| c == '_' || c == ' ') && trimmed.matches('_').count() >= 3);
        if is_hr {
            out.push(format!("{}{}{}", fg(BORDER_SUBTLE), "─".repeat(w), RESET));
            i += 1;
            continue;
        }

        // 7. Pipe tables
        if trimmed.contains('|')
            && i + 1 < raw_lines.len()
            && TABLE_SEP_RE.is_match(raw_lines[i + 1].trim())
        {
            let mut rows = vec![parse_table_row(trimmed)];
            i += 2;
            while i < raw_lines.len() {
                let r = raw_lines[i].trim();
                if r.is_empty() || !r.contains('|') {
                    break;
                }
                rows.push(parse_table_row(r));
                i += 1;
            }
            out.extend(render_table(&rows, w));
            continue;
        }

        // 8. Blockquotes & Callouts
        if let Some(after_gt) = trimmed.strip_prefix('>') {
            let content = after_gt.strip_prefix(' ').unwrap_or(after_gt);
            if let Some(caps) = CALLOUT_RE.captures(content.trim()) {
                let kind = &caps[1];
                let rest_txt = caps[2].trim();
                let (icon, col) = match kind {
                    "TIP" => ("✦", ACCENT_CLEAN),
                    "IMPORTANT" => ("◆", ACCENT_AHEAD),
                    "WARNING" => ("▲", ACCENT_DIRTY),
                    "CAUTION" => ("✖", ACCENT_ERR),
                    _ => ("ℹ", ACCENT_AHEAD),
                };
                out.push(format!(
                    "{}┃ {}{}{} {}{}",
                    fg(col),
                    BOLD,
                    icon,
                    if rest_txt.is_empty() {
                        format!(" {}", kind)
                    } else {
                        format!(" {} — {}", kind, rest_txt)
                    },
                    RESET,
                    ""
                ));
            } else {
                let styled = render_inline_md(content, &format!("{}{}", ITALIC, fg(FG_SECONDARY)));
                let pfx = format!("{}│{} ", fg(BORDER_SUBTLE), RESET);
                out.extend(wrap_ansi_lines(&styled, w, &pfx, &pfx));
            }
            i += 1;
            continue;
        }

        // 9. Lists & Task Lists
        let indent_spaces = line.bytes().take_while(|&b| b == b' ').count();
        let level = (indent_spaces / 2).min(4);
        let indent_str = "  ".repeat(level);
        if let Some(item_rest) = trimmed
            .strip_prefix("- [x] ")
            .or_else(|| trimmed.strip_prefix("- [X] "))
            .or_else(|| trimmed.strip_prefix("* [x] "))
            .or_else(|| trimmed.strip_prefix("* [X] "))
        {
            let styled = render_inline_md(item_rest, &format!("{}{}", STRIKE, fg(FG_MUTED)));
            let fp = format!("{}{}☑{} ", indent_str, fg(ACCENT_CLEAN), RESET);
            let cp = format!("{}  ", indent_str);
            out.extend(wrap_ansi_lines(&styled, w, &fp, &cp));
            i += 1;
            continue;
        }
        if let Some(item_rest) = trimmed
            .strip_prefix("- [ ] ")
            .or_else(|| trimmed.strip_prefix("* [ ] "))
        {
            let styled = render_inline_md(item_rest, &fg(FG_PRIMARY));
            let fp = format!("{}{}☐{} ", indent_str, fg(ACCENT_AHEAD), RESET);
            let cp = format!("{}  ", indent_str);
            out.extend(wrap_ansi_lines(&styled, w, &fp, &cp));
            i += 1;
            continue;
        }
        if let Some(item_rest) = trimmed
            .strip_prefix("- ")
            .or_else(|| trimmed.strip_prefix("* "))
            .or_else(|| trimmed.strip_prefix("+ "))
        {
            let bullet = if level == 0 { "•" } else { "◦" };
            let styled = render_inline_md(item_rest, &fg(FG_PRIMARY));
            let fp = format!("{}{}{}{} ", indent_str, fg(ACCENT_AHEAD), bullet, RESET);
            let cp = format!("{}  ", indent_str);
            out.extend(wrap_ansi_lines(&styled, w, &fp, &cp));
            i += 1;
            continue;
        }
        if let Some(caps) = ORDERED_LIST_RE.captures(line) {
            let num = &caps[2];
            let item_rest = &caps[3];
            let styled = render_inline_md(item_rest, &fg(FG_PRIMARY));
            let fp = format!("{}{}{}.{} ", indent_str, fg(ACCENT_AHEAD), num, RESET);
            let cp = format!("{}{}", indent_str, " ".repeat(num.len() + 2));
            out.extend(wrap_ansi_lines(&styled, w, &fp, &cp));
            i += 1;
            continue;
        }

        // 10. Paragraphs (skip lines that are pure HTML wrapper tags)
        let stripped_html = HTML_TAG_RE.replace_all(trimmed, "").trim().to_string();
        if stripped_html.is_empty() {
            i += 1;
            continue;
        }
        let styled = render_inline_md(trimmed, &fg(FG_PRIMARY));
        out.extend(wrap_ansi_lines(&styled, w, "", ""));
        i += 1;
    }

    if out.len() > max_lines {
        out.truncate(max_lines);
    }
    if out.is_empty() {
        out.push(format!("{}(Archivo vacío){}", fg(FG_MUTED), RESET));
    }
    (out, false)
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_is_md_ext() {
        assert!(is_md_ext(".md"));
        assert!(is_md_ext(".markdown"));
        assert!(!is_md_ext(".tex"));
        assert!(!is_md_ext(".txt"));
    }

    #[test]
    fn test_render_markdown_preview_rich() {
        let seq = QL_COUNTER.fetch_add(1, Ordering::Relaxed);
        let md_path =
            ensure_cache_dir().join(format!("test_md_ansi_{}_{}.md", std::process::id(), seq));
        let content = "\
---
title: Nota de Física
date: 2026-12-26
---

# Título Principal

## Sección con Matemáticas

Texto en **negrita** con `código`, enlace [docs](https://example.com) y $E = mc^2$.

- [x] Hecho
- [ ] Pendiente

| Variable | Valor |
|---|---|
| $c$ | $3\\times 10^8$ |

```rust
fn main() { println!(\"ok\"); }
```
";
        fs::write(&md_path, content).expect("write temp md");
        let pdf_sibling = sibling_pdf(&md_path);
        let (lines, is_bin) = render_markdown_preview(&md_path, 60, 200);
        let _ = fs::remove_file(&md_path);

        assert!(!is_bin);
        assert!(!lines.is_empty());
        assert!(!pdf_sibling.exists(), "must NOT compile a PDF file");

        let joined = lines.join("\n");
        assert!(joined.contains("Nota de Física"));
        assert!(joined.contains('━'));
        assert!(joined.contains('☑'));
        assert!(joined.contains('☐'));
        assert!(joined.contains('┌'));
        assert!(joined.contains("╭─"));
        assert!(joined.contains('²'));
        assert!(joined.contains("×"));
        assert!(joined.contains("docs"));
        assert!(!joined.contains("**negrita**"));
        assert!(!joined.contains("title: Nota"));
    }
}
