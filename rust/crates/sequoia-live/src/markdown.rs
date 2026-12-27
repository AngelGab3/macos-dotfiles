use crate::theme::{
    bg, display_width, fg, pad_vis, render_unicode_table, truncate_vis, ACCENT_AHEAD, ACCENT_CLEAN,
    ACCENT_DIRTY, ACCENT_ERR, BG_CARD_ALT, BOLD, BORDER_SUBTLE, FG_FAINT, FG_MUTED, FG_PRIMARY,
    FG_SECONDARY, ITALIC, RESET, STRIKE, UNDERLINE,
};
use regex::Regex;
use sequoia_core::macos::{enriched_path, resolve_bin, run_command_timeout};
use sha1::{Digest, Sha1};
use std::collections::HashMap;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::LazyLock;
use std::time::Duration;

pub const CACHE_DIR: &str = "/tmp/sequoia_live_cache";
static EQ_SEQ: AtomicU64 = AtomicU64::new(1);

static HTML_TAG_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"</?[A-Za-z][^>]*>").unwrap());
static TABLE_SEP_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^\|?\s*:?-{3,}:?\s*(\|\s*:?-{3,}:?\s*)*\|?\s*$").unwrap()
});
static FRAC_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\\frac\{([^{}]+)\}\{([^{}]+)\}").unwrap());
static MATHBB_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\\mathbb\{([A-Z])\}").unwrap());
static TEX_WRAP_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\\(?:mathrm|mathcal|operatorname|text|mathbf|mathit)\{([^{}]+)\}").unwrap()
});
static ORDERED_LIST_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(\s*)(\d+)\.\s+(.*)$").unwrap());
static CALLOUT_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\[!(NOTE|TIP|IMPORTANT|WARNING|CAUTION)\]\s*(.*)$").unwrap());
static IDENT_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\b([A-Za-z_][A-Za-z0-9_]*)\b").unwrap());
static TEX_CMD_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(\\[A-Za-z@]+)").unwrap());

const CODE_KW: &[&str] = &[
    "def", "class", "return", "import", "from", "as", "if", "elif", "else", "for", "while", "in",
    "not", "and", "or", "try", "except", "finally", "with", "True", "False", "None", "const",
    "let", "var", "fn", "pub", "struct", "int", "double", "float", "char", "void", "include",
];

pub fn ensure_cache_dir() -> PathBuf {
    let p = PathBuf::from(CACHE_DIR);
    let _ = fs::create_dir_all(&p);
    p
}

pub fn sha1_hex16(input: &str) -> String {
    let mut h = Sha1::new();
    h.update(input.as_bytes());
    let d = h.finalize();
    d[..8].iter().map(|b| format!("{:02x}", b)).collect()
}

pub fn pretty_tex_math(expr: &str) -> String {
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
    s = TEX_WRAP_RE.replace_all(&s, "$1").into_owned();

    // Word-boundary LaTeX command replacement so \intextsep / \lectureheader stay intact
    s = TEX_CMD_RE
        .replace_all(&s, |caps: &regex::Captures| {
            let cmd = &caps[1];
            match cmd {
                "\\hookrightarrow" => "↪",
                "\\Leftrightarrow" => "⇔",
                "\\leftrightarrow" => "↔",
                "\\Rightarrow" => "⇒",
                "\\rightarrow" => "→",
                "\\leftarrow" => "←",
                "\\subseteq" => "⊆",
                "\\subset" => "⊂",
                "\\approx" => "≈",
                "\\forall" => "∀",
                "\\exists" => "∃",
                "\\partial" => "∂",
                "\\lambda" => "λ",
                "\\Lambda" => "Λ",
                "\\infty" => "∞",
                "\\nabla" => "∇",
                "\\notin" => "∉",
                "\\equiv" => "≡",
                "\\times" => "×",
                "\\alpha" => "α",
                "\\gamma" => "γ",
                "\\Gamma" => "Γ",
                "\\delta" => "δ",
                "\\Delta" => "Δ",
                "\\theta" => "θ",
                "\\Theta" => "Θ",
                "\\sigma" => "σ",
                "\\Sigma" => "Σ",
                "\\omega" => "ω",
                "\\Omega" => "Ω",
                "\\kappa" => "κ",
                "\\epsilon" | "\\varepsilon" => "ε",
                "\\varphi" | "\\phi" => "φ",
                "\\beta" => "β",
                "\\zeta" => "ζ",
                "\\sqrt" => "√",
                "\\cdot" => "·",
                "\\prod" => "∏",
                "\\int" => "∫",
                "\\sum" => "∑",
                "\\leq" | "\\le" => "≤",
                "\\geq" | "\\ge" => "≥",
                "\\neq" | "\\ne" => "≠",
                "\\cup" => "∪",
                "\\cap" => "∩",
                "\\Phi" => "Φ",
                "\\psi" => "ψ",
                "\\Psi" => "Ψ",
                "\\rho" => "ρ",
                "\\tau" => "τ",
                "\\chi" => "χ",
                "\\eta" => "η",
                "\\xi" => "ξ",
                "\\pi" => "π",
                "\\Pi" => "Π",
                "\\mu" => "μ",
                "\\nu" => "ν",
                "\\pm" => "±",
                "\\in" => "∈",
                "\\to" => "→",
                "\\cong" => "≅",
                "\\mapsto" => "↦",
                "\\mid" => "∣",
                "\\oplus" => "⊕",
                "\\otimes" => "⊗",
                "\\circ" => "∘",
                other => other,
            }
            .to_string()
        })
        .into_owned();

    const SUB_SUP: &[(&str, &str)] = &[
        ("\\,", " "),
        ("\\;", " "),
        ("\\!", ""),
        ("^2", "²"),
        ("^3", "³"),
        ("^n", "ⁿ"),
        ("_0", "₀"),
        ("_1", "₁"),
        ("_2", "₂"),
        ("_3", "₃"),
        ("_4", "₄"),
        ("_5", "₅"),
        ("_6", "₆"),
        ("_7", "₇"),
        ("_8", "₈"),
        ("_9", "₉"),
        ("_n", "ₙ"),
        ("_i", "ᵢ"),
        ("_k", "ₖ"),
    ];
    for (from, to) in SUB_SUP {
        if s.contains(from) {
            s = s.replace(from, to);
        }
    }
    s
}

fn tint_code(line: &str, lang: &str) -> String {
    let l = lang.trim().to_ascii_lowercase();
    let t = line.trim_start();
    if (l == "py" || l == "python" || l == "sh" || l == "bash" || l == "yaml") && t.starts_with('#')
    {
        return format!("{}{}{}", fg(FG_FAINT), line, RESET);
    }
    if (l == "c" || l == "cpp" || l == "rs" || l == "rust" || l == "js" || l == "ts")
        && t.starts_with("//")
    {
        return format!("{}{}{}", fg(FG_FAINT), line, RESET);
    }
    if l == "tex" || l == "latex" {
        if t.starts_with('%') {
            return format!("{}{}{}", fg(FG_FAINT), line, RESET);
        }
        let col = fg(ACCENT_AHEAD);
        return TEX_CMD_RE
            .replace_all(line, |c: &regex::Captures| format!("{}{}{}", col, &c[1], RESET))
            .into_owned();
    }
    let col = fg(ACCENT_AHEAD);
    IDENT_RE
        .replace_all(line, |c: &regex::Captures| {
            let word = &c[1];
            if CODE_KW.contains(&word) {
                format!("{}{}{}", col, word, RESET)
            } else {
                word.to_string()
            }
        })
        .into_owned()
}

pub fn render_inline_md(text: &str, base_style: &str) -> String {
    let mut out = String::with_capacity(text.len() + 32);
    out.push_str(base_style);
    let mut rest = text;

    while !rest.is_empty() {
        if let Some(after) = rest.strip_prefix('`') {
            if let Some(end) = after.find('`') {
                out.push_str(&format!(
                    "{}{} {} {}{}",
                    bg(BG_CARD_ALT),
                    fg(ACCENT_DIRTY),
                    &after[..end],
                    RESET,
                    base_style
                ));
                rest = &after[end + 1..];
                continue;
            }
        }
        if rest.starts_with('$') && !rest.starts_with("$$") {
            let after = &rest[1..];
            if let Some(end) = after.find('$') {
                let expr = &after[..end];
                if !expr.is_empty() && !expr.starts_with(' ') && !expr.ends_with(' ') {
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
        if let Some(after) = rest.strip_prefix("![") {
            if let Some(mid) = after.find("](") {
                let after_mid = &after[mid + 2..];
                if let Some(end) = after_mid.find(')') {
                    let alt = &after[..mid];
                    out.push_str(&format!(
                        "{}🖼 {}{}{}",
                        fg(ACCENT_CLEAN),
                        if alt.is_empty() { "imagen" } else { alt },
                        RESET,
                        base_style
                    ));
                    rest = &after_mid[end + 1..];
                    continue;
                }
            }
        }
        if let Some(after) = rest.strip_prefix("[[") {
            if let Some(end) = after.find("]]") {
                let inner = &after[..end];
                let disp = inner.split('|').next_back().unwrap_or(inner);
                out.push_str(&format!(
                    "{}{}{}{}{}",
                    UNDERLINE,
                    fg(ACCENT_AHEAD),
                    disp,
                    RESET,
                    base_style
                ));
                rest = &after[end + 2..];
                continue;
            }
        }
        if let Some(after) = rest.strip_prefix('[') {
            if let Some(mid) = after.find("](") {
                let label = &after[..mid];
                if !label.contains('\n') && !label.contains('[') {
                    let after_mid = &after[mid + 2..];
                    if let Some(end) = after_mid.find(')') {
                        let clean = HTML_TAG_RE.replace_all(label, "");
                        out.push_str(&format!(
                            "{}{}{}{}{}",
                            UNDERLINE,
                            fg(ACCENT_AHEAD),
                            clean,
                            RESET,
                            base_style
                        ));
                        rest = &after_mid[end + 1..];
                        continue;
                    }
                }
            }
        }
        if let Some(after) = rest.strip_prefix("**") {
            if let Some(end) = after.find("**") {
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
        if let Some(after) = rest.strip_prefix("~~") {
            if let Some(end) = after.find("~~") {
                out.push_str(&format!(
                    "{}{}{}{}{}",
                    STRIKE,
                    fg(FG_FAINT),
                    &after[..end],
                    RESET,
                    base_style
                ));
                rest = &after[end + 2..];
                continue;
            }
        }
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
        // Inline HTML tags: <i>, <em>, <b>, <strong>, <code>, <br>, and strip wrappers
        if rest.starts_with('<') {
            if let Some(gt) = rest.find('>') {
                let tag = rest[1..gt].trim();
                let tag_low = tag.to_ascii_lowercase();
                if tag_low == "i" || tag_low == "em" {
                    let close_tag = if tag_low == "i" { "</i>" } else { "</em>" };
                    let after = &rest[gt + 1..];
                    if let Some(end) = after.to_ascii_lowercase().find(close_tag) {
                        let is = format!("{}{}", base_style, ITALIC);
                        out.push_str(&render_inline_md(&after[..end], &is));
                        out.push_str(RESET);
                        out.push_str(base_style);
                        rest = &after[end + close_tag.len()..];
                        continue;
                    }
                    rest = after;
                    continue;
                }
                if tag_low == "b" || tag_low == "strong" {
                    let close_tag = if tag_low == "b" { "</b>" } else { "</strong>" };
                    let after = &rest[gt + 1..];
                    if let Some(end) = after.to_ascii_lowercase().find(close_tag) {
                        let bs = format!("{}{}", BOLD, fg(FG_PRIMARY));
                        out.push_str(&render_inline_md(&after[..end], &bs));
                        out.push_str(RESET);
                        out.push_str(base_style);
                        rest = &after[end + close_tag.len()..];
                        continue;
                    }
                    rest = after;
                    continue;
                }
                if tag_low == "code" {
                    let after = &rest[gt + 1..];
                    if let Some(end) = after.to_ascii_lowercase().find("</code>") {
                        out.push_str(&format!(
                            "{}{} {} {}{}",
                            bg(BG_CARD_ALT),
                            fg(ACCENT_DIRTY),
                            &after[..end],
                            RESET,
                            base_style
                        ));
                        rest = &after[end + 7..];
                        continue;
                    }
                }
                if tag_low == "br" || tag_low == "br/" || tag_low == "br /" {
                    out.push(' ');
                    rest = &rest[gt + 1..];
                    continue;
                }
                if tag_low.starts_with('/')
                    || tag_low == "p"
                    || tag_low.starts_with("p ")
                    || tag_low.starts_with("div")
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

pub fn wrap_ansi_lines(styled: &str, max_w: usize, first_prefix: &str, cont_prefix: &str) -> Vec<String> {
    let first_avail = max_w.saturating_sub(display_width(first_prefix)).max(8);
    let cont_avail = max_w.saturating_sub(display_width(cont_prefix)).max(8);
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

fn parse_pipe_row(line: &str) -> Vec<String> {
    line.trim()
        .trim_start_matches('|')
        .trim_end_matches('|')
        .split('|')
        .map(|s| s.trim().to_string())
        .collect()
}

/// Renders Markdown from an in-memory buffer.
/// Returns `((src_line_1based, ansi_line) list, display_equations)`.
pub fn render_markdown_str(text: &str, width: usize) -> (Vec<(usize, String)>, Vec<(String, String)>) {
    let norm = text.replace("\r\n", "\n").replace('\r', "\n").replace('\t', "    ");
    let raw_lines: Vec<&str> = norm.lines().collect();
    let w = width.max(20);
    let mut out: Vec<(usize, String)> = Vec::new();
    let mut equations: Vec<(String, String)> = Vec::new();
    let mut i = 0usize;

    // YAML frontmatter pill
    if raw_lines.first().map(|l| l.trim()) == Some("---") {
        if let Some(end_off) = raw_lines[1..raw_lines.len().min(32)]
            .iter()
            .position(|l| l.trim() == "---" || l.trim() == "...")
        {
            let mut pills = Vec::new();
            for fm in &raw_lines[1..=end_off] {
                if let Some((k, v)) = fm.split_once(':') {
                    let kl = k.trim().to_ascii_lowercase();
                    let val = v.trim().trim_matches('"').trim_matches('\'');
                    if !val.is_empty()
                        && matches!(kl.as_str(), "title" | "titulo" | "date" | "fecha" | "tags" | "author")
                    {
                        pills.push(val.to_string());
                    }
                }
            }
            if !pills.is_empty() {
                out.push((
                    1,
                    truncate_vis(
                        &format!("{}◆ {}{}{}", fg(ACCENT_AHEAD), fg(FG_MUTED), pills.join(" · "), RESET),
                        w,
                    ),
                ));
                out.push((0, format!("{}{}{}", fg(BORDER_SUBTLE), "─".repeat(w), RESET)));
                out.push((0, String::new()));
            }
            i = end_off + 2;
        }
    }

    let mut in_comment = false;
    while i < raw_lines.len() {
        let src_ln = i + 1;
        let line = raw_lines[i];
        let trimmed = line.trim();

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

        // Fenced code blocks
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            let fence = &trimmed[..3];
            let lang = trimmed[3..].trim().split_whitespace().next().unwrap_or("code");
            let dashes = w.saturating_sub(lang.len() + 4).max(2);
            out.push((
                src_ln,
                format!(
                    "{}╭─ {}{}{}{} {}{}",
                    fg(BORDER_SUBTLE),
                    fg(ACCENT_AHEAD),
                    lang,
                    RESET,
                    fg(BORDER_SUBTLE),
                    "─".repeat(dashes),
                    RESET
                ),
            ));
            i += 1;
            while i < raw_lines.len() {
                if raw_lines[i].trim().starts_with(fence) {
                    i += 1;
                    break;
                }
                let tinted = tint_code(raw_lines[i], lang);
                out.push((
                    i + 1,
                    format!(
                        "{}│{} {}",
                        fg(BORDER_SUBTLE),
                        RESET,
                        truncate_vis(&tinted, w.saturating_sub(2).max(4))
                    ),
                ));
                i += 1;
            }
            out.push((
                0,
                format!(
                    "{}╰{}{}",
                    fg(BORDER_SUBTLE),
                    "─".repeat(w.saturating_sub(1).max(2)),
                    RESET
                ),
            ));
            continue;
        }

        // Display math block: $$ ... $$
        if trimmed.starts_with("$$") {
            let mut expr_lines: Vec<(usize, String)> = Vec::new();
            if trimmed.len() > 2 && trimmed.ends_with("$$") && trimmed != "$$" {
                expr_lines.push((src_ln, trimmed[2..trimmed.len() - 2].trim().to_string()));
                i += 1;
            } else {
                i += 1;
                while i < raw_lines.len() {
                    if raw_lines[i].trim().starts_with("$$") {
                        i += 1;
                        break;
                    }
                    expr_lines.push((i + 1, raw_lines[i].trim().to_string()));
                    i += 1;
                }
            }
            let raw_expr = expr_lines
                .iter()
                .map(|(_, s)| s.as_str())
                .collect::<Vec<_>>()
                .join(" ")
                .trim()
                .to_string();
            if !raw_expr.is_empty() {
                let eq_idx = equations.len() + 1;
                equations.push((format!("Ecuación {}", eq_idx), raw_expr));
                for (mln, el) in &expr_lines {
                    let pretty = pretty_tex_math(el);
                    out.push((
                        *mln,
                        format!(
                            "{}┃ {}{}{}{}",
                            fg(ACCENT_AHEAD),
                            ITALIC,
                            fg(FG_PRIMARY),
                            truncate_vis(&pretty, w.saturating_sub(2).max(4)),
                            RESET
                        ),
                    ));
                }
            }
            continue;
        }

        if trimmed.is_empty() {
            if out.last().map(|(_, l)| !l.is_empty()).unwrap_or(false) {
                out.push((0, String::new()));
            }
            i += 1;
            continue;
        }

        // Headings
        let hashes = trimmed.bytes().take_while(|&b| b == b'#').count();
        if (1..=6).contains(&hashes) && trimmed.as_bytes().get(hashes) == Some(&b' ') {
            let raw = trimmed[hashes + 1..].trim();
            if hashes <= 2 && out.last().map(|(_, l)| !l.is_empty()).unwrap_or(false) {
                out.push((0, String::new()));
            }
            match hashes {
                1 => {
                    let s = render_inline_md(raw, &format!("{}{}", BOLD, fg(FG_PRIMARY)));
                    let rlen = display_width(&s).clamp(6, w);
                    out.push((src_ln, truncate_vis(&s, w)));
                    out.push((0, format!("{}{}{}", fg(ACCENT_AHEAD), "━".repeat(rlen), RESET)));
                }
                2 => {
                    let s = render_inline_md(raw, &format!("{}{}", BOLD, fg(ACCENT_AHEAD)));
                    let rlen = display_width(&s).clamp(6, w);
                    out.push((src_ln, truncate_vis(&s, w)));
                    out.push((0, format!("{}{}{}", fg(BORDER_SUBTLE), "─".repeat(rlen), RESET)));
                }
                3 => {
                    let s = render_inline_md(raw, &format!("{}{}", BOLD, fg(FG_PRIMARY)));
                    out.push((
                        src_ln,
                        truncate_vis(&format!("{}▸ {}{}", fg(ACCENT_AHEAD), s, RESET), w),
                    ));
                }
                _ => {
                    let s = render_inline_md(raw, &format!("{}{}", BOLD, fg(FG_SECONDARY)));
                    out.push((
                        src_ln,
                        truncate_vis(&format!("{}· {}{}", fg(FG_MUTED), s, RESET), w),
                    ));
                }
            }
            i += 1;
            continue;
        }

        // Horizontal rule
        if trimmed.len() >= 3
            && (trimmed.chars().all(|c| c == '-' || c == ' ') && trimmed.matches('-').count() >= 3
                || trimmed.chars().all(|c| c == '*' || c == ' ') && trimmed.matches('*').count() >= 3
                || trimmed.chars().all(|c| c == '_' || c == ' ') && trimmed.matches('_').count() >= 3)
        {
            out.push((src_ln, format!("{}{}{}", fg(BORDER_SUBTLE), "─".repeat(w), RESET)));
            i += 1;
            continue;
        }

        // Pipe table (map header & body rows to their exact source lines!)
        if trimmed.contains('|')
            && i + 1 < raw_lines.len()
            && TABLE_SEP_RE.is_match(raw_lines[i + 1].trim())
        {
            let headers = parse_pipe_row(trimmed);
            let hdr_src = src_ln;
            i += 2;
            let mut rows = Vec::new();
            let mut row_srcs = Vec::new();
            while i < raw_lines.len() {
                let r = raw_lines[i].trim();
                if r.is_empty() || !r.contains('|') {
                    break;
                }
                rows.push(parse_pipe_row(r));
                row_srcs.push(i + 1);
                i += 1;
            }
            let tbl = render_unicode_table(&headers, &[], &rows, &HashMap::new(), w);
            // Expected layout: 0=top border, 1=header, 2=sep, 3..3+rows=body, last=bottom border
            for (ti, tline) in tbl.into_iter().enumerate() {
                let mapped = if ti == 1 {
                    hdr_src
                } else if ti >= 3 && ti - 3 < row_srcs.len() {
                    row_srcs[ti - 3]
                } else {
                    0
                };
                out.push((mapped, tline));
            }
            continue;
        }

        // Blockquotes / callouts
        if let Some(after_gt) = trimmed.strip_prefix('>') {
            let content = after_gt.strip_prefix(' ').unwrap_or(after_gt);
            if let Some(caps) = CALLOUT_RE.captures(content.trim()) {
                let kind = &caps[1];
                let rest = caps[2].trim();
                let (icon, col) = match kind {
                    "TIP" => ("✦", ACCENT_CLEAN),
                    "IMPORTANT" => ("◆", ACCENT_AHEAD),
                    "WARNING" => ("▲", ACCENT_DIRTY),
                    "CAUTION" => ("✖", ACCENT_ERR),
                    _ => ("ℹ", ACCENT_AHEAD),
                };
                let label = if rest.is_empty() {
                    format!("{} {}", icon, kind)
                } else {
                    format!("{} {} — {}", icon, kind, rest)
                };
                out.push((src_ln, format!("{}┃ {}{}{}", fg(col), BOLD, label, RESET)));
            } else {
                let styled = render_inline_md(content, &format!("{}{}", ITALIC, fg(FG_SECONDARY)));
                let pfx = format!("{}│{} ", fg(BORDER_SUBTLE), RESET);
                for wl in wrap_ansi_lines(&styled, w, &pfx, &pfx) {
                    out.push((src_ln, wl));
                }
            }
            i += 1;
            continue;
        }

        // Lists / task lists
        let indent = (line.bytes().take_while(|&b| b == b' ').count() / 2).min(4);
        let ind = "  ".repeat(indent);
        if let Some(r) = trimmed
            .strip_prefix("- [x] ")
            .or_else(|| trimmed.strip_prefix("- [X] "))
            .or_else(|| trimmed.strip_prefix("* [x] "))
        {
            let styled = render_inline_md(r, &format!("{}{}", STRIKE, fg(FG_MUTED)));
            for wl in wrap_ansi_lines(
                &styled,
                w,
                &format!("{}{}☑{} ", ind, fg(ACCENT_CLEAN), RESET),
                &format!("{}  ", ind),
            ) {
                out.push((src_ln, wl));
            }
            i += 1;
            continue;
        }
        if let Some(r) = trimmed.strip_prefix("- [ ] ").or_else(|| trimmed.strip_prefix("* [ ] ")) {
            let styled = render_inline_md(r, &fg(FG_PRIMARY));
            for wl in wrap_ansi_lines(
                &styled,
                w,
                &format!("{}{}☐{} ", ind, fg(ACCENT_AHEAD), RESET),
                &format!("{}  ", ind),
            ) {
                out.push((src_ln, wl));
            }
            i += 1;
            continue;
        }
        if let Some(r) = trimmed
            .strip_prefix("- ")
            .or_else(|| trimmed.strip_prefix("* "))
            .or_else(|| trimmed.strip_prefix("+ "))
        {
            let b = if indent == 0 { "•" } else { "◦" };
            let styled = render_inline_md(r, &fg(FG_PRIMARY));
            for wl in wrap_ansi_lines(
                &styled,
                w,
                &format!("{}{}{}{} ", ind, fg(ACCENT_AHEAD), b, RESET),
                &format!("{}  ", ind),
            ) {
                out.push((src_ln, wl));
            }
            i += 1;
            continue;
        }
        if let Some(caps) = ORDERED_LIST_RE.captures(line) {
            let num = &caps[2];
            let styled = render_inline_md(&caps[3], &fg(FG_PRIMARY));
            for wl in wrap_ansi_lines(
                &styled,
                w,
                &format!("{}{}{}.{} ", ind, fg(ACCENT_AHEAD), num, RESET),
                &format!("{}{}", ind, " ".repeat(num.len() + 2)),
            ) {
                out.push((src_ln, wl));
            }
            i += 1;
            continue;
        }

        let cleaned = HTML_TAG_RE.replace_all(trimmed, "").trim().to_string();
        if cleaned.is_empty() {
            i += 1;
            continue;
        }
        let styled = render_inline_md(trimmed, &fg(FG_PRIMARY));
        for wl in wrap_ansi_lines(&styled, w, "", "") {
            out.push((src_ln, wl));
        }
        i += 1;
    }

    if out.is_empty() {
        out.push((0, format!("{}(Buffer vacío){}", fg(FG_MUTED), RESET)));
    }
    (out, equations)
}

/// Renders live LaTeX document outline + collects display equations for Typst PNG preview.
pub fn render_latex_str(text: &str, width: usize) -> (Vec<(usize, String)>, Vec<(String, String)>) {
    let w = width.max(20);
    let mut out: Vec<(usize, String)> = Vec::new();
    let mut equations: Vec<(String, String)> = Vec::new();
    let raw_lines: Vec<&str> = text.lines().collect();
    let mut i = 0usize;

    let extract_brace = |s: &str, cmd: &str| -> Option<String> {
        let rest = s.strip_prefix(cmd)?;
        let rest = rest.strip_prefix('*').unwrap_or(rest);
        let rest = rest.strip_prefix('{')?;
        let end = rest.rfind('}')?;
        Some(rest[..end].to_string())
    };

    while i < raw_lines.len() {
        let src_ln = i + 1;
        let line = raw_lines[i];
        let t = line.trim();
        if t.is_empty() {
            if out.last().map(|(_, l)| !l.is_empty()).unwrap_or(false) {
                out.push((0, String::new()));
            }
            i += 1;
            continue;
        }
        if t.starts_with('%') {
            i += 1;
            continue;
        }

        // Display math: \[ ... \] or $$ ... $$ or \begin{equation|align}
        if t.starts_with("\\[")
            || t.starts_with("$$")
            || t.starts_with("\\begin{equation")
            || t.starts_with("\\begin{align")
            || t.starts_with("\\begin{gather")
        {
            let mut body: Vec<(usize, String)> = Vec::new();
            let end_marker = if t.starts_with("\\[") {
                "\\]"
            } else if t.starts_with("$$") {
                "$$"
            } else if t.starts_with("\\begin{equation") {
                "\\end{equation"
            } else if t.starts_with("\\begin{align") {
                "\\end{align"
            } else {
                "\\end{gather"
            };
            if t.starts_with("\\[") && t.contains("\\]") {
                let inner = t.trim_start_matches("\\[").trim_end_matches("\\]").trim();
                body.push((src_ln, inner.to_string()));
                i += 1;
            } else if t.starts_with("$$") && t.len() > 2 && t.ends_with("$$") {
                let inner = t[2..t.len() - 2].trim();
                body.push((src_ln, inner.to_string()));
                i += 1;
            } else {
                i += 1;
                while i < raw_lines.len() {
                    let rt = raw_lines[i].trim();
                    if rt.contains(end_marker) {
                        i += 1;
                        break;
                    }
                    if !rt.is_empty() && !rt.starts_with("\\label{") {
                        body.push((i + 1, rt.to_string()));
                    }
                    i += 1;
                }
            }
            let expr = body
                .iter()
                .map(|(_, s)| s.as_str())
                .collect::<Vec<_>>()
                .join(" ")
                .trim()
                .to_string();
            if !expr.is_empty() {
                let idx = equations.len() + 1;
                equations.push((format!("Ecuación {}", idx), expr));
                for (bln, bl) in &body {
                    out.push((
                        *bln,
                        format!(
                            "{}┃ {}{}{}{}",
                            fg(ACCENT_AHEAD),
                            ITALIC,
                            fg(FG_PRIMARY),
                            truncate_vis(&pretty_tex_math(bl), w.saturating_sub(2).max(4)),
                            RESET
                        ),
                    ));
                }
            }
            continue;
        }

        if let Some(title) = extract_brace(t, "\\title") {
            let s = format!("{}{}{}{}", BOLD, fg(FG_PRIMARY), pretty_tex_math(&title), RESET);
            let rlen = display_width(&s).clamp(6, w);
            out.push((src_ln, truncate_vis(&s, w)));
            out.push((0, format!("{}{}{}", fg(ACCENT_AHEAD), "━".repeat(rlen), RESET)));
            i += 1;
            continue;
        }
        if let Some(sec) = extract_brace(t, "\\section") {
            if out.last().map(|(_, l)| !l.is_empty()).unwrap_or(false) {
                out.push((0, String::new()));
            }
            let s = format!("{}{}{}{}", BOLD, fg(ACCENT_AHEAD), pretty_tex_math(&sec), RESET);
            let rlen = display_width(&s).clamp(6, w);
            out.push((src_ln, truncate_vis(&s, w)));
            out.push((0, format!("{}{}{}", fg(BORDER_SUBTLE), "─".repeat(rlen), RESET)));
            i += 1;
            continue;
        }
        if let Some(sub) = extract_brace(t, "\\subsection") {
            out.push((
                src_ln,
                truncate_vis(
                    &format!("{}▸ {}{}{}{}", fg(ACCENT_AHEAD), BOLD, fg(FG_PRIMARY), pretty_tex_math(&sub), RESET),
                    w,
                ),
            ));
            i += 1;
            continue;
        }
        if let Some(subsub) = extract_brace(t, "\\subsubsection") {
            out.push((
                src_ln,
                truncate_vis(
                    &format!("{}· {}{}{}{}", fg(FG_MUTED), BOLD, fg(FG_SECONDARY), pretty_tex_math(&subsub), RESET),
                    w,
                ),
            ));
            i += 1;
            continue;
        }
        if let Some(item) = t.strip_prefix("\\item ") {
            let rendered = render_inline_md(&pretty_tex_math(item), &fg(FG_PRIMARY));
            for wl in wrap_ansi_lines(
                &rendered,
                w,
                &format!("{}•{} ", fg(ACCENT_AHEAD), RESET),
                "  ",
            ) {
                out.push((src_ln, wl));
            }
            i += 1;
            continue;
        }
        // Skip boilerplate preamble/end markers
        if t.starts_with("\\documentclass")
            || t.starts_with("\\usepackage")
            || t.starts_with("\\begin{document")
            || t.starts_with("\\end{document")
            || t.starts_with("\\begin{itemize")
            || t.starts_with("\\end{itemize")
            || t.starts_with("\\begin{enumerate")
            || t.starts_with("\\end{enumerate")
            || t.starts_with("\\maketitle")
            || t.starts_with("\\author")
            || t.starts_with("\\date")
        {
            i += 1;
            continue;
        }

        let clean = pretty_tex_math(
            &t.replace("\\textbf{", "**")
                .replace("\\emph{", "*")
                .replace("\\textit{", "*"),
        );
        let styled = render_inline_md(&clean, &fg(FG_PRIMARY));
        for wl in wrap_ansi_lines(&styled, w, "", "") {
            out.push((src_ln, wl));
        }
        i += 1;
    }

    if out.is_empty() {
        out.push((0, format!("{}(Documento LaTeX vacío){}", fg(FG_MUTED), RESET)));
    }
    (out, equations)
}

fn pandoc_bin() -> String {
    resolve_bin(
        "pandoc",
        &[
            "/opt/homebrew/bin/pandoc",
            "/usr/local/bin/pandoc",
            "/Applications/quarto/bin/tools/aarch64/pandoc",
            "/Applications/quarto/bin/tools/x86_64/pandoc",
        ],
    )
}

fn typst_bin() -> String {
    resolve_bin(
        "typst",
        &[
            "/opt/homebrew/bin/typst",
            "/usr/local/bin/typst",
            "/Applications/quarto/bin/tools/aarch64/typst",
            "/Applications/quarto/bin/tools/x86_64/typst",
        ],
    )
}

/// Renders a single LaTeX math expression to a cached PNG via pandoc -> typst.
pub fn render_equation_png(expr: &str) -> Option<PathBuf> {
    let trimmed = expr.trim();
    if trimmed.is_empty() {
        return None;
    }
    let cache = ensure_cache_dir();
    let hash = sha1_hex16(&format!("eq_v1|{}", trimmed));
    let out_png = cache.join(format!("eq_{}.png", hash));
    if out_png.is_file() && fs::metadata(&out_png).map(|m| m.len() > 0).unwrap_or(false) {
        return Some(out_png);
    }

    let pandoc = pandoc_bin();
    let typst = typst_bin();
    if !Path::new(&pandoc).is_file() || !Path::new(&typst).is_file() {
        return None;
    }

    // 1. Convert LaTeX math -> Typst math via pandoc
    let input_md = format!("$${}$$\n", trimmed);
    let mut pcmd = Command::new(&pandoc);
    pcmd.env("PATH", enriched_path())
        .args(["--from=markdown+tex_math_dollars", "-t", "typst"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = pcmd.spawn().ok()?;
    if let Some(mut sin) = child.stdin.take() {
        let _ = sin.write_all(input_md.as_bytes());
    }
    let pout = child.wait_with_output().ok()?;
    if !pout.status.success() {
        return None;
    }
    let typ_math = String::from_utf8_lossy(&pout.stdout).trim().to_string();
    if typ_math.is_empty() {
        return None;
    }

    // 2. Compile Typst snippet -> PNG
    let seq = EQ_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp_png = cache.join(format!("eq_{}_{}_{}.png", hash, std::process::id(), seq));
    let tmp_typ = cache.join(format!("eq_{}_{}_{}.typ", hash, std::process::id(), seq));
    let doc = format!(
        "#set page(width: auto, height: auto, margin: 10pt, fill: rgb(\"#f5f6fa\"))\n#set text(size: 16pt, fill: rgb(\"#282930\"))\n{}\n",
        typ_math
    );
    fs::write(&tmp_typ, doc).ok()?;

    let mut tcmd = Command::new(&typst);
    tcmd.env("PATH", enriched_path())
        .args(["compile", "--format", "png", "--ppi", "220"])
        .arg(&tmp_typ)
        .arg(&tmp_png);
    let ok = run_command_timeout(&mut tcmd, Duration::from_secs(8))
        .map(|o| o.status.success())
        .unwrap_or(false);
    let _ = fs::remove_file(&tmp_typ);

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

// Keep unused-warning clean for pad_vis helper used in tables/tests
#[allow(dead_code)]
fn _pad_ref(s: &str, w: usize) -> String {
    pad_vis(s, w)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_markdown_str_and_equations() {
        let md = "\
---
title: Física Live
---

# Energía

**Fórmula** con $\\alpha + \\beta$:

$$\\int_0^\\infty e^{-x^2}\\,dx = \\frac{\\sqrt{\\pi}}{2}$$

- [x] Hecho
- [ ] Pendiente

| A | B |
|---|---|
| 1 | 2 |
";
        let (mapped, eqs) = render_markdown_str(md, 60);
        let joined = mapped.iter().map(|(_, s)| s.as_str()).collect::<Vec<_>>().join("\n");
        let strip_re = Regex::new(r"\x1b\[[0-9;]*[A-Za-z]").unwrap();
        let plain = strip_re.replace_all(&joined, "");
        assert!(plain.contains("Física Live"));
        assert!(plain.contains("α + β"), "plain was:\n{}", plain);
        assert!(plain.contains('☑'));
        assert!(plain.contains('☐'));
        assert!(plain.contains('┌'));
        assert_eq!(eqs.len(), 1);
    }

    #[test]
    fn test_inline_html_and_line_map() {
        let md = "# Título\n\n<p><i>\"Comprender la geometría\"</i></p>\n\n| X | Y |\n|---|---|\n| 1 | 2 |\n";
        let (mapped, _) = render_markdown_str(md, 60);
        let joined = mapped.iter().map(|(_, s)| s.as_str()).collect::<Vec<_>>().join("\n");
        let strip_re = Regex::new(r"\x1b\[[0-9;]*[A-Za-z]").unwrap();
        let plain = strip_re.replace_all(&joined, "");
        assert!(!plain.contains("<p>"), "literal <p> leaked: {}", plain);
        assert!(!plain.contains("<i>"), "literal <i> leaked: {}", plain);
        assert!(plain.contains("Comprender la geometría"));
        assert!(mapped.iter().any(|(ln, _)| *ln == 3));
        assert!(mapped.iter().any(|(ln, _)| *ln == 7));
    }

    #[test]
    fn test_equation_png_cached() {
        let png = render_equation_png("E = mc^2 + \\int_0^1 x\\,dx").expect("equation png");
        assert!(png.is_file());
        assert!(fs::metadata(&png).unwrap().len() > 200);
        let png2 = render_equation_png("E = mc^2 + \\int_0^1 x\\,dx").expect("cached eq png");
        assert_eq!(png, png2);
    }
}
