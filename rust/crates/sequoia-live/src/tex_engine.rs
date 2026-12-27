use crate::markdown::{ensure_cache_dir, sha1_hex16};
use regex::Regex;
use sequoia_core::macos::{enriched_path, resolve_bin, run_command_timeout};
use std::collections::HashMap;
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

static PDF_SEQ: AtomicU64 = AtomicU64::new(1);
static PAGE_COUNT_CACHE: LazyLock<Mutex<HashMap<(String, i64), usize>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

#[derive(Debug, Clone)]
pub struct TexCompileResult {
    pub ok: bool,
    pub pdf_path: Option<PathBuf>,
    pub elapsed_ms: u64,
    pub errors: Vec<String>,
    pub log_tail: Vec<String>,
}

fn gs_bin() -> String {
    resolve_bin("gs", &["/usr/local/bin/gs", "/opt/homebrew/bin/gs"])
}

fn latexmk_bin() -> String {
    resolve_bin("latexmk", &["/Library/TeX/texbin/latexmk"])
}

fn pdflatex_bin() -> String {
    resolve_bin("pdflatex", &["/Library/TeX/texbin/pdflatex"])
}

fn synctex_bin() -> String {
    resolve_bin("synctex", &["/Library/TeX/texbin/synctex"])
}

fn mtime_ns(path: &Path) -> Option<i64> {
    let m = fs::metadata(path).ok()?;
    Some(m.mtime() * 1_000_000_000 + m.mtime_nsec())
}

pub fn sibling_pdf(tex_path: &Path) -> PathBuf {
    tex_path.with_extension("pdf")
}

pub fn is_pdf_stale(tex_path: &Path) -> bool {
    let pdf = sibling_pdf(tex_path);
    let (Some(tm), Some(pm)) = (mtime_ns(tex_path), mtime_ns(&pdf)) else {
        return true;
    };
    tm > pm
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
    let mut cmd = Command::new(gs_bin());
    cmd.env("PATH", enriched_path())
        .args(["-q", "-dNODISPLAY", "-dNOSAFER", "-c", &ps_cmd]);
    if let Ok(out) = run_command_timeout(&mut cmd, Duration::from_secs(6)) {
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

pub fn invalidate_pdf_page_cache(pdf_path: &Path) {
    let p_str = pdf_path.to_string_lossy().into_owned();
    PAGE_COUNT_CACHE.lock().unwrap().retain(|k, _| k.0 != p_str);
}

pub fn render_pdf_page(pdf_path: &Path, page: usize) -> Option<PathBuf> {
    let mt = mtime_ns(pdf_path)?;
    let page = page.max(1);
    let cache = ensure_cache_dir();
    let digest = sha1_hex16(&format!("texpdf|{}|{}|{}", pdf_path.display(), mt, page));
    let out_png = cache.join(format!("texpdf_{}.png", digest));
    if out_png.is_file() && fs::metadata(&out_png).map(|m| m.len() > 0).unwrap_or(false) {
        return Some(out_png);
    }

    let seq = PDF_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp_png = cache.join(format!("texpdf_{}_{}_{}.png", digest, std::process::id(), seq));
    let mut cmd = Command::new(gs_bin());
    cmd.env("PATH", enriched_path())
        .args([
            "-q",
            "-dNOPAUSE",
            "-dBATCH",
            "-sDEVICE=png16m",
            "-r150",
            &format!("-dFirstPage={}", page),
            &format!("-dLastPage={}", page),
            &format!("-sOutputFile={}", tmp_png.display()),
        ])
        .arg(pdf_path);
    let ok = run_command_timeout(&mut cmd, Duration::from_secs(12))
        .map(|o| o.status.success())
        .unwrap_or(false);

    if ok && tmp_png.is_file() && fs::metadata(&tmp_png).map(|m| m.len() > 0).unwrap_or(false) {
        if fs::rename(&tmp_png, &out_png).is_err() {
            let _ = fs::copy(&tmp_png, &out_png);
            let _ = fs::remove_file(&tmp_png);
        }
        return Some(out_png);
    }
    let _ = fs::remove_file(&tmp_png);
    None
}

pub fn synctex_page_for_line(tex_path: &Path, pdf_path: &Path, line: usize) -> Option<usize> {
    if line == 0 || !tex_path.is_file() || !pdf_path.is_file() {
        return None;
    }
    let input_spec = format!("{}:1:{}", line, tex_path.display());
    let mut cmd = Command::new(synctex_bin());
    cmd.env("PATH", enriched_path())
        .args(["view", "-i", &input_spec, "-o"])
        .arg(pdf_path);
    if let Some(parent) = pdf_path.parent() {
        if !parent.as_os_str().is_empty() {
            cmd.current_dir(parent);
        }
    }
    let out = run_command_timeout(&mut cmd, Duration::from_secs(2)).ok()?;
    if !out.status.success() {
        return None;
    }
    let txt = String::from_utf8_lossy(&out.stdout);
    for ln in txt.lines() {
        if let Some(rest) = ln.trim().strip_prefix("Page:") {
            if let Ok(pg) = rest.trim().parse::<usize>() {
                return Some(pg.max(1));
            }
        }
    }
    None
}

pub fn compile_latex_pdf(tex_path: &Path) -> TexCompileResult {
    let t0 = Instant::now();
    let latexmk = latexmk_bin();
    let pdflatex = pdflatex_bin();
    let Some(fname) = tex_path.file_name() else {
        return TexCompileResult {
            ok: false,
            pdf_path: None,
            elapsed_ms: 0,
            errors: vec!["Ruta .tex inválida".to_string()],
            log_tail: Vec::new(),
        };
    };

    let mut cmd = if Path::new(&latexmk).is_file() {
        let mut c = Command::new(&latexmk);
        c.args([
            "-pdf",
            "-synctex=1",
            "-interaction=nonstopmode",
            "-halt-on-error",
            "-file-line-error",
        ]);
        c
    } else if Path::new(&pdflatex).is_file() {
        let mut c = Command::new(&pdflatex);
        c.args([
            "-synctex=1",
            "-interaction=nonstopmode",
            "-halt-on-error",
            "-file-line-error",
        ]);
        c
    } else {
        return TexCompileResult {
            ok: false,
            pdf_path: None,
            elapsed_ms: 0,
            errors: vec!["No se encontró latexmk ni pdflatex en PATH".to_string()],
            log_tail: Vec::new(),
        };
    };

    if let Some(parent) = tex_path.parent() {
        if !parent.as_os_str().is_empty() {
            cmd.current_dir(parent);
        }
    }
    cmd.env("PATH", enriched_path()).arg(fname);

    let out = match run_command_timeout(&mut cmd, Duration::from_secs(45)) {
        Ok(o) => o,
        Err(e) => {
            return TexCompileResult {
                ok: false,
                pdf_path: None,
                elapsed_ms: t0.elapsed().as_millis() as u64,
                errors: vec![format!("Error ejecutando LaTeX: {}", e)],
                log_tail: Vec::new(),
            };
        }
    };

    let elapsed_ms = t0.elapsed().as_millis() as u64;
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
    let ok = out.status.success()
        && pdf.is_file()
        && fs::metadata(&pdf).map(|m| m.len() > 0).unwrap_or(false);
    if ok {
        invalidate_pdf_page_cache(&pdf);
    }
    errors.truncate(20);
    let tail_start = non_empty.len().saturating_sub(14);
    TexCompileResult {
        ok,
        pdf_path: if ok { Some(pdf) } else { None },
        elapsed_ms,
        errors,
        log_tail: non_empty[tail_start..].to_vec(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::png_dimensions;

    #[test]
    fn test_compile_render_and_synctex() {
        let seq = PDF_SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = ensure_cache_dir().join(format!("test_tex_{}_{}", std::process::id(), seq));
        let _ = fs::create_dir_all(&dir);
        let tex_path = dir.join("sample.tex");
        let content = r#"\documentclass{article}
\begin{document}
Hola LaTeX: $E = mc^2$.
\end{document}
"#;
        fs::write(&tex_path, content).expect("write tex");

        let res = compile_latex_pdf(&tex_path);
        assert!(res.ok, "latex failed: {:?}", res.errors);
        let pdf_path = res.pdf_path.expect("pdf path");
        assert!(pdf_path.is_file());

        let pages = get_pdf_page_count(&pdf_path);
        assert!(pages >= 1);

        let png = render_pdf_page(&pdf_path, 1).expect("render page 1 png");
        let (w, h) = png_dimensions(&png).expect("valid png");
        assert!(w > 0 && h > 0);

        let pg = synctex_page_for_line(&tex_path, &pdf_path, 3);
        assert_eq!(pg, Some(1));

        let _ = fs::remove_file(&png);
        let _ = fs::remove_dir_all(&dir);
    }
}
