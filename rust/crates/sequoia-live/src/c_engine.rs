use crate::markdown::{ensure_cache_dir, sha1_hex16};
use crate::theme::{
    fg, render_unicode_table, truncate_vis, ACCENT_AHEAD, ACCENT_CLEAN, ACCENT_DIRTY, ACCENT_ERR,
    BOLD, BORDER_SUBTLE, FG_FAINT, FG_MUTED, FG_PRIMARY, FG_SECONDARY, RESET,
};
use sequoia_core::config::scripts_dir;
use sequoia_core::macos::{enriched_path, resolve_bin, run_command_timeout};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Default)]
pub struct VisualOutput {
    pub lines: Vec<String>,
    pub images: Vec<(String, PathBuf)>,
    pub elapsed_ms: u64,
    pub ok: bool,
    pub subtitle: String,
}

// ── Comment stripper (preserves strings/newlines) ───────────────────────────
fn strip_c_comments(src: &str) -> String {
    let bytes = src.as_bytes();
    let mut out = String::with_capacity(src.len());
    let mut i = 0usize;
    let mut in_str = false;
    let mut in_chr = false;
    while i < bytes.len() {
        let b = bytes[i];
        if in_str {
            let ch = src[i..].chars().next().unwrap();
            out.push(ch);
            if b == b'\\' && i + 1 < bytes.len() {
                i += 1;
                let esc = src[i..].chars().next().unwrap();
                out.push(esc);
                i += esc.len_utf8();
                continue;
            }
            if b == b'"' {
                in_str = false;
            }
            i += ch.len_utf8();
            continue;
        }
        if in_chr {
            let ch = src[i..].chars().next().unwrap();
            out.push(ch);
            if b == b'\\' && i + 1 < bytes.len() {
                i += 1;
                let esc = src[i..].chars().next().unwrap();
                out.push(esc);
                i += esc.len_utf8();
                continue;
            }
            if b == b'\'' {
                in_chr = false;
            }
            i += ch.len_utf8();
            continue;
        }
        if b == b'"' {
            in_str = true;
            out.push('"');
            i += 1;
            continue;
        }
        if b == b'\'' {
            in_chr = true;
            out.push('\'');
            i += 1;
            continue;
        }
        if b == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'/' {
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        if b == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'*' {
            i += 2;
            while i + 1 < bytes.len() && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                if bytes[i] == b'\n' {
                    out.push('\n');
                }
                i += 1;
            }
            i = (i + 2).min(bytes.len());
            continue;
        }
        let ch = src[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn find_matching_delim(s: &str, open_idx: usize, open_b: u8, close_b: u8) -> Option<usize> {
    let bytes = s.as_bytes();
    let mut depth = 0usize;
    let mut i = open_idx;
    let mut in_str = false;
    while i < bytes.len() {
        let b = bytes[i];
        if in_str {
            if b == b'\\' {
                i += 2;
                continue;
            }
            if b == b'"' {
                in_str = false;
            }
            i += 1;
            continue;
        }
        if b == b'"' {
            in_str = true;
        } else if b == open_b {
            depth += 1;
        } else if b == close_b {
            depth = depth.saturating_sub(1);
            if depth == 0 {
                return Some(i);
            }
        }
        i += 1;
    }
    None
}

fn collapse_ws(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn render_cfg_block(body: &str, prefix: &str, max_w: usize, out: &mut Vec<String>, depth: usize) {
    if depth > 6 {
        out.push(format!("{}{}│ … (anidamiento profundo){}", prefix, fg(FG_FAINT), RESET));
        return;
    }
    let bytes = body.as_bytes();
    let mut i = 0usize;
    let mut pending_stmts: Vec<String> = Vec::new();

    let flush_pending = |stmts: &mut Vec<String>, out: &mut Vec<String>| {
        if stmts.is_empty() {
            return;
        }
        let joined = stmts.join(" ; ");
        stmts.clear();
        let avail = max_w.saturating_sub(prefix.len() + 6).max(10);
        out.push(format!(
            "{}{}│{} {}{}{}",
            prefix,
            fg(BORDER_SUBTLE),
            RESET,
            fg(FG_PRIMARY),
            truncate_vis(&joined, avail),
            RESET
        ));
    };

    while i < bytes.len() {
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }
        let rest = &body[i..];

        // Skip preprocessor lines inside bodies
        if rest.starts_with('#') {
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }

        // if (...)
        if rest.starts_with("if")
            && rest.as_bytes().get(2).map(|c| c.is_ascii_whitespace() || *c == b'(').unwrap_or(false)
        {
            flush_pending(&mut pending_stmts, out);
            if let Some(p_open) = rest.find('(') {
                if let Some(p_close) = find_matching_delim(rest, p_open, b'(', b')') {
                    let cond = collapse_ws(&rest[p_open + 1..p_close]);
                    out.push(format!(
                        "{}{}◇ if{} ({}{}{})",
                        prefix,
                        fg(ACCENT_AHEAD),
                        RESET,
                        fg(FG_PRIMARY),
                        truncate_vis(&cond, max_w.saturating_sub(prefix.len() + 10).max(8)),
                        RESET
                    ));
                    let mut after = i + p_close + 1;
                    while after < bytes.len() && bytes[after].is_ascii_whitespace() {
                        after += 1;
                    }
                    let (then_body, next_idx) = extract_stmt_or_block(body, after);
                    out.push(format!("{}{}├─ Sí ─▶{}", prefix, fg(ACCENT_CLEAN), RESET));
                    let child_pfx = format!("{}│  ", prefix);
                    render_cfg_block(&then_body, &child_pfx, max_w, out, depth + 1);
                    i = next_idx;
                    // Optional else
                    while i < bytes.len() && bytes[i].is_ascii_whitespace() {
                        i += 1;
                    }
                    if body[i..].starts_with("else")
                        && body[i..]
                            .as_bytes()
                            .get(4)
                            .map(|c| c.is_ascii_whitespace() || *c == b'{')
                            .unwrap_or(false)
                    {
                        let mut e_idx = i + 4;
                        while e_idx < bytes.len() && bytes[e_idx].is_ascii_whitespace() {
                            e_idx += 1;
                        }
                        let (else_body, after_else) = extract_stmt_or_block(body, e_idx);
                        out.push(format!("{}{}└─ No ─▶{}", prefix, fg(ACCENT_DIRTY), RESET));
                        let else_pfx = format!("{}   ", prefix);
                        render_cfg_block(&else_body, &else_pfx, max_w, out, depth + 1);
                        i = after_else;
                    }
                    continue;
                }
            }
        }

        // for (...) / while (...)
        for kw in ["for", "while"] {
            if rest.starts_with(kw)
                && rest
                    .as_bytes()
                    .get(kw.len())
                    .map(|c| c.is_ascii_whitespace() || *c == b'(')
                    .unwrap_or(false)
            {
                flush_pending(&mut pending_stmts, out);
                if let Some(p_open) = rest.find('(') {
                    if let Some(p_close) = find_matching_delim(rest, p_open, b'(', b')') {
                        let cond = collapse_ws(&rest[p_open + 1..p_close]);
                        out.push(format!(
                            "{}{}↻ {}{} ({}{}{})",
                            prefix,
                            fg(ACCENT_AHEAD),
                            kw,
                            RESET,
                            fg(FG_SECONDARY),
                            truncate_vis(&cond, max_w.saturating_sub(prefix.len() + 12).max(8)),
                            RESET
                        ));
                        let mut after = i + p_close + 1;
                        while after < bytes.len() && bytes[after].is_ascii_whitespace() {
                            after += 1;
                        }
                        let (loop_body, next_idx) = extract_stmt_or_block(body, after);
                        let child_pfx = format!("{}│  ", prefix);
                        render_cfg_block(&loop_body, &child_pfx, max_w, out, depth + 1);
                        out.push(format!("{}{}╰──↩{}", prefix, fg(FG_FAINT), RESET));
                        i = next_idx;
                        continue;
                    }
                }
            }
        }

        // switch (...)
        if rest.starts_with("switch")
            && rest
                .as_bytes()
                .get(6)
                .map(|c| c.is_ascii_whitespace() || *c == b'(')
                .unwrap_or(false)
        {
            flush_pending(&mut pending_stmts, out);
            if let Some(p_open) = rest.find('(') {
                if let Some(p_close) = find_matching_delim(rest, p_open, b'(', b')') {
                    let expr = collapse_ws(&rest[p_open + 1..p_close]);
                    out.push(format!(
                        "{}{}◈ switch{} ({})",
                        prefix,
                        fg(ACCENT_AHEAD),
                        RESET,
                        truncate_vis(&expr, max_w.saturating_sub(prefix.len() + 14).max(8))
                    ));
                    let mut after = i + p_close + 1;
                    while after < bytes.len() && bytes[after].is_ascii_whitespace() {
                        after += 1;
                    }
                    let (sw_body, next_idx) = extract_stmt_or_block(body, after);
                    for sw_ln in sw_body.lines() {
                        let st = sw_ln.trim();
                        if st.starts_with("case ") || st.starts_with("default:") {
                            out.push(format!(
                                "{}{}├─ {}{}",
                                prefix,
                                fg(ACCENT_DIRTY),
                                truncate_vis(st, max_w.saturating_sub(prefix.len() + 5).max(8)),
                                RESET
                            ));
                        }
                    }
                    i = next_idx;
                    continue;
                }
            }
        }

        // return ...;
        if rest.starts_with("return")
            && rest
                .as_bytes()
                .get(6)
                .map(|c| c.is_ascii_whitespace() || *c == b';' || *c == b'(')
                .unwrap_or(false)
        {
            flush_pending(&mut pending_stmts, out);
            let semi = rest.find(';').unwrap_or(rest.len());
            let stmt = collapse_ws(&rest[..semi]);
            out.push(format!(
                "{}{}╰─ {} ─╯{}",
                prefix,
                fg(ACCENT_CLEAN),
                truncate_vis(&stmt, max_w.saturating_sub(prefix.len() + 8).max(8)),
                RESET
            ));
            i += (semi + 1).min(rest.len());
            continue;
        }

        // Nested brace block
        if bytes[i] == b'{' {
            flush_pending(&mut pending_stmts, out);
            if let Some(close) = find_matching_delim(body, i, b'{', b'}') {
                render_cfg_block(&body[i + 1..close], prefix, max_w, out, depth + 1);
                i = close + 1;
                continue;
            }
        }

        // Generic simple statement ending in ';'
        let semi = rest.find(';').unwrap_or(rest.len());
        let stmt = collapse_ws(&rest[..semi]);
        if !stmt.is_empty() {
            pending_stmts.push(stmt);
            if pending_stmts.len() >= 2 {
                flush_pending(&mut pending_stmts, out);
            }
        }
        i += (semi + 1).min(rest.len());
    }
    flush_pending(&mut pending_stmts, out);
}

fn extract_stmt_or_block(body: &str, start: usize) -> (String, usize) {
    let bytes = body.as_bytes();
    if start >= bytes.len() {
        return (String::new(), start);
    }
    if bytes[start] == b'{' {
        if let Some(close) = find_matching_delim(body, start, b'{', b'}') {
            return (body[start + 1..close].to_string(), close + 1);
        }
    }
    let rest = &body[start..];
    let semi = rest.find(';').unwrap_or(rest.len());
    let next = (start + semi + 1).min(bytes.len());
    (body[start..next].to_string(), next)
}

/// Builds a pure-Rust Control Flow Graph (CFG) flowchart for all functions in C source.
pub fn build_c_flowchart(src: &str, width: usize) -> Vec<String> {
    let cleaned = strip_c_comments(src);
    let w = width.max(24);
    let mut out = Vec::new();
    let mut i = 0usize;
    let bytes = cleaned.as_bytes();
    let mut fn_count = 0usize;

    while i < bytes.len() {
        // Skip preprocessor lines
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }
        if bytes[i] == b'#' {
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        // Scan for next '{' or ';'
        let mut j = i;
        while j < bytes.len() && bytes[j] != b'{' && bytes[j] != b';' {
            j += 1;
        }
        if j >= bytes.len() {
            break;
        }
        if bytes[j] == b';' {
            i = j + 1;
            continue;
        }
        let header = collapse_ws(&cleaned[i..j]);
        if let Some(close) = find_matching_delim(&cleaned, j, b'{', b'}') {
            // Heuristic: C function definition has '(' and ')' before '{' and isn't control/struct
            let is_fn = header.contains('(')
                && header.contains(')')
                && !header.starts_with("typedef ")
                && !header.starts_with("struct ")
                && !header.starts_with("enum ")
                && !header.starts_with("union ");
            if is_fn {
                fn_count += 1;
                if !out.is_empty() {
                    out.push(String::new());
                }
                let dashes = w.saturating_sub(header.len().min(w - 6) + 5).max(2);
                out.push(format!(
                    "{}╭─ {}{}{} {}{}",
                    fg(ACCENT_AHEAD),
                    BOLD,
                    truncate_vis(&header, w.saturating_sub(6)),
                    RESET,
                    fg(BORDER_SUBTLE),
                    "─".repeat(dashes)
                ));
                let body = &cleaned[j + 1..close];
                render_cfg_block(body, "  ", w, &mut out, 0);
                out.push(format!(
                    "{}╰{}{}",
                    fg(BORDER_SUBTLE),
                    "─".repeat(w.saturating_sub(1).max(2)),
                    RESET
                ));
            }
            i = close + 1;
        } else {
            break;
        }
    }

    if fn_count == 0 {
        out.push(format!(
            "{}No se detectaron funciones C para diagramar.{}",
            fg(FG_MUTED),
            RESET
        ));
    }
    out
}

// ── Unicode Braille Canvas (2×4 subpixels per cell) ─────────────────────────
fn braille_bit(dx: usize, dy: usize) -> u8 {
    match (dx, dy) {
        (0, 0) => 0x01,
        (0, 1) => 0x02,
        (0, 2) => 0x04,
        (0, 3) => 0x40,
        (1, 0) => 0x08,
        (1, 1) => 0x10,
        (1, 2) => 0x20,
        (1, 3) => 0x80,
        _ => 0,
    }
}

fn fmt_compact(v: f64) -> String {
    if v.abs() >= 1e4 || (v != 0.0 && v.abs() < 1e-2) {
        format!("{:.2e}", v)
    } else if (v - v.round()).abs() < 1e-6 && v.abs() < 1e6 {
        format!("{}", v.round() as i64)
    } else {
        format!("{:.2}", v)
    }
}

pub fn render_braille_chart(
    title: &str,
    pts: &[(f64, f64)],
    scatter: bool,
    width: usize,
    height: usize,
) -> Vec<String> {
    if pts.is_empty() {
        return Vec::new();
    }
    let y_label_w = 8usize;
    let cw = width.saturating_sub(y_label_w + 2).clamp(16, 80);
    let ch = height.clamp(6, 16);
    let pw = cw * 2;
    let ph = ch * 4;

    let mut min_x = f64::INFINITY;
    let mut max_x = f64::NEG_INFINITY;
    let mut min_y = f64::INFINITY;
    let mut max_y = f64::NEG_INFINITY;
    for &(x, y) in pts {
        if x.is_finite() && y.is_finite() {
            min_x = min_x.min(x);
            max_x = max_x.max(x);
            min_y = min_y.min(y);
            max_y = max_y.max(y);
        }
    }
    if !min_x.is_finite() || !min_y.is_finite() {
        return Vec::new();
    }
    if (max_x - min_x).abs() < 1e-12 {
        min_x -= 1.0;
        max_x += 1.0;
    }
    if (max_y - min_y).abs() < 1e-12 {
        min_y -= 1.0;
        max_y += 1.0;
    }

    let mut grid = vec![vec![0u8; cw]; ch];
    let set_px = |g: &mut [Vec<u8>], x: isize, y: isize| {
        if x >= 0 && y >= 0 && (x as usize) < pw && (y as usize) < ph {
            let ux = x as usize;
            let uy = y as usize;
            g[uy / 4][ux / 2] |= braille_bit(ux % 2, uy % 4);
        }
    };
    let map_pt = |x: f64, y: f64| -> (isize, isize) {
        let px = ((x - min_x) / (max_x - min_x) * (pw - 1) as f64).round() as isize;
        let py = ((max_y - y) / (max_y - min_y) * (ph - 1) as f64).round() as isize;
        (px, py)
    };

    if scatter {
        for &(x, y) in pts {
            if x.is_finite() && y.is_finite() {
                let (px, py) = map_pt(x, y);
                set_px(&mut grid, px, py);
            }
        }
    } else {
        for win in pts.windows(2) {
            let (x0, y0) = win[0];
            let (x1, y1) = win[1];
            if !(x0.is_finite() && y0.is_finite() && x1.is_finite() && y1.is_finite()) {
                continue;
            }
            let (mut px0, mut py0) = map_pt(x0, y0);
            let (px1, py1) = map_pt(x1, y1);
            let dx = (px1 - px0).abs();
            let sx = if px0 < px1 { 1 } else { -1 };
            let dy = -(py1 - py0).abs();
            let sy = if py0 < py1 { 1 } else { -1 };
            let mut err = dx + dy;
            loop {
                set_px(&mut grid, px0, py0);
                if px0 == px1 && py0 == py1 {
                    break;
                }
                let e2 = 2 * err;
                if e2 >= dy {
                    err += dy;
                    px0 += sx;
                }
                if e2 <= dx {
                    err += dx;
                    py0 += sy;
                }
            }
        }
    }

    let mut out = Vec::new();
    out.push(format!(
        "{}{}◆ {}{}  {}({} pts){}",
        BOLD,
        fg(ACCENT_AHEAD),
        title,
        RESET,
        fg(FG_MUTED),
        pts.len(),
        RESET
    ));
    for (ri, row) in grid.iter().enumerate() {
        let lbl = if ri == 0 {
            format!("{:>7}", fmt_compact(max_y))
        } else if ri == ch - 1 {
            format!("{:>7}", fmt_compact(min_y))
        } else {
            "       ".to_string()
        };
        let mut s = String::with_capacity(cw * 3);
        for &bits in row {
            s.push(char::from_u32(0x2800 + bits as u32).unwrap_or(' '));
        }
        out.push(format!(
            "{}{} {}│{}{}{}{}",
            fg(FG_MUTED),
            lbl,
            fg(BORDER_SUBTLE),
            fg(ACCENT_AHEAD),
            s,
            RESET,
            ""
        ));
    }
    out.push(format!(
        "{}        └{}{}",
        fg(BORDER_SUBTLE),
        "─".repeat(cw),
        RESET
    ));
    let x_lo = fmt_compact(min_x);
    let x_hi = fmt_compact(max_x);
    let gap = cw.saturating_sub(x_lo.len() + x_hi.len()).max(1);
    out.push(format!(
        "{}         {}{}{}{}",
        fg(FG_MUTED),
        x_lo,
        " ".repeat(gap),
        x_hi,
        RESET
    ));
    out
}

pub fn render_bar_chart(title: &str, items: &[(String, f64)], width: usize) -> Vec<String> {
    if items.is_empty() {
        return Vec::new();
    }
    let max_val = items
        .iter()
        .map(|(_, v)| v.abs())
        .fold(0.0f64, f64::max)
        .max(1e-12);
    let lbl_w = items.iter().map(|(l, _)| l.len()).max().unwrap_or(4).clamp(4, 14);
    let bar_max = width.saturating_sub(lbl_w + 12).clamp(8, 48);
    let mut out = Vec::new();
    out.push(format!("{}{}◆ {}{}", BOLD, fg(ACCENT_AHEAD), title, RESET));
    let blocks = [' ', '▏', '▎', '▍', '▌', '▋', '▊', '▉', '█'];
    for (lbl, val) in items.iter().take(16) {
        let ratio = (val.abs() / max_val).clamp(0.0, 1.0);
        let full_eighths = (ratio * bar_max as f64 * 8.0).round() as usize;
        let full = full_eighths / 8;
        let rem = full_eighths % 8;
        let mut bar = "█".repeat(full);
        if rem > 0 && full < bar_max {
            bar.push(blocks[rem]);
        }
        let col = if *val >= 0.0 { ACCENT_AHEAD } else { ACCENT_ERR };
        out.push(format!(
            "{}{:<w$}{} {}│{} {}{}{} {}{}{}",
            fg(FG_SECONDARY),
            truncate_vis(lbl, lbl_w),
            RESET,
            fg(BORDER_SUBTLE),
            RESET,
            fg(col),
            bar,
            RESET,
            fg(FG_MUTED),
            fmt_compact(*val),
            RESET,
            w = lbl_w
        ));
    }
    out
}

fn parse_splot_pairs(raw: &str) -> Vec<(f64, f64)> {
    raw.split(';')
        .filter_map(|p| {
            let (xs, ys) = p.split_once(',')?;
            Some((xs.trim().parse::<f64>().ok()?, ys.trim().parse::<f64>().ok()?))
        })
        .collect()
}

fn parse_splot_output(stdout: &str, width: usize) -> Vec<String> {
    let mut out = Vec::new();
    let mut plain_lines = Vec::new();
    let mut tbl_title = String::new();
    let mut tbl_headers: Vec<String> = Vec::new();
    let mut tbl_rows: Vec<Vec<String>> = Vec::new();
    let mut in_table = false;

    for ln in stdout.lines() {
        if let Some(rest) = ln.strip_prefix("@SPLOT_LINE|") {
            let (title, data) = rest.split_once('|').unwrap_or(("Línea", rest));
            let pts = parse_splot_pairs(data);
            out.extend(render_braille_chart(title, &pts, false, width, 10));
            out.push(String::new());
        } else if let Some(rest) = ln.strip_prefix("@SPLOT_SCATTER|") {
            let (title, data) = rest.split_once('|').unwrap_or(("Dispersión", rest));
            let pts = parse_splot_pairs(data);
            out.extend(render_braille_chart(title, &pts, true, width, 10));
            out.push(String::new());
        } else if let Some(rest) = ln.strip_prefix("@SPLOT_BAR|") {
            let (title, data) = rest.split_once('|').unwrap_or(("Barras", rest));
            let items: Vec<(String, f64)> = data
                .split(';')
                .filter_map(|p| {
                    let (k, v) = p.split_once(':')?;
                    Some((k.trim().to_string(), v.trim().parse::<f64>().ok()?))
                })
                .collect();
            out.extend(render_bar_chart(title, &items, width));
            out.push(String::new());
        } else if let Some(rest) = ln.strip_prefix("@SPLOT_MATRIX|") {
            let parts: Vec<&str> = rest.splitn(4, '|').collect();
            if parts.len() == 4 {
                let title = parts[0];
                let rows = parts[1].parse::<usize>().unwrap_or(0);
                let cols = parts[2].parse::<usize>().unwrap_or(0);
                let vals: Vec<String> = parts[3].split(',').map(|s| s.trim().to_string()).collect();
                if rows > 0 && cols > 0 {
                    let mut mrows = Vec::new();
                    for r in 0..rows.min(14) {
                        let start = r * cols;
                        let end = (start + cols).min(vals.len());
                        if start < end {
                            mrows.push(vals[start..end].to_vec());
                        }
                    }
                    out.push(format!(
                        "{}{}◆ {} ({}×{}){}",
                        BOLD,
                        fg(ACCENT_AHEAD),
                        title,
                        rows,
                        cols,
                        RESET
                    ));
                    out.extend(render_unicode_table(&[], &[], &mrows, &HashMap::new(), width));
                    out.push(String::new());
                }
            }
        } else if let Some(rest) = ln.strip_prefix("@SPLOT_TABLE_BEGIN|") {
            let (title, hdrs) = rest.split_once('|').unwrap_or(("Tabla", rest));
            tbl_title = title.to_string();
            tbl_headers = hdrs
                .split(',')
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect();
            tbl_rows.clear();
            in_table = true;
        } else if let Some(rest) = ln.strip_prefix("@SPLOT_TABLE_ROW|") {
            if in_table {
                tbl_rows.push(rest.split(',').map(|s| s.trim().to_string()).collect());
            }
        } else if ln == "@SPLOT_TABLE_END" {
            if in_table {
                out.push(format!("{}{}◆ {}{}", BOLD, fg(ACCENT_AHEAD), tbl_title, RESET));
                out.extend(render_unicode_table(
                    &tbl_headers,
                    &[],
                    &tbl_rows,
                    &HashMap::new(),
                    width,
                ));
                out.push(String::new());
                in_table = false;
            }
        } else {
            plain_lines.push(ln.to_string());
        }
    }

    if !plain_lines.is_empty() {
        out.push(format!("{}── stdout ──{}", fg(FG_FAINT), RESET));
        for l in plain_lines.iter().take(120) {
            out.push(format!("{}{}{}", fg(FG_SECONDARY), l, RESET));
        }
    }
    if out.is_empty() {
        out.push(format!("{}(Sin salida){}", fg(FG_MUTED), RESET));
    }
    out
}

pub fn run_c_code(src: &str, cwd: Option<&Path>, width: usize) -> VisualOutput {
    let t0 = Instant::now();
    let cache = ensure_cache_dir();
    let hash = sha1_hex16(&format!("c_v1|{}", src));
    let c_path = cache.join(format!("csrc_{}.c", hash));
    let bin_path = cache.join(format!("cbin_{}", hash));
    let include_dir = scripts_dir().join("live");

    if !bin_path.is_file() {
        if let Err(e) = fs::write(&c_path, src) {
            return VisualOutput {
                lines: vec![format!("{}Error escribiendo fuente C: {}{}", fg(ACCENT_ERR), e, RESET)],
                ok: false,
                elapsed_ms: t0.elapsed().as_millis() as u64,
                subtitle: "error".into(),
                ..Default::default()
            };
        }
        let clang = resolve_bin("clang", &["/usr/bin/clang", "/opt/homebrew/bin/clang"]);
        let mut ccmd = Command::new(&clang);
        ccmd.env("PATH", enriched_path())
            .args(["-O0", "-lm"])
            .arg(format!("-I{}", include_dir.display()))
            .arg(&c_path)
            .arg("-o")
            .arg(&bin_path);
        match run_command_timeout(&mut ccmd, Duration::from_secs(12)) {
            Ok(out) if out.status.success() && bin_path.is_file() => {}
            Ok(out) => {
                let err = String::from_utf8_lossy(&out.stderr);
                let mut lines = vec![format!("{}{}Error de compilación (clang){}", BOLD, fg(ACCENT_ERR), RESET), String::new()];
                for l in err.lines().take(30) {
                    lines.push(format!("{}{}{}", fg(ACCENT_ERR), l, RESET));
                }
                return VisualOutput {
                    lines,
                    ok: false,
                    elapsed_ms: t0.elapsed().as_millis() as u64,
                    subtitle: "clang error".into(),
                    ..Default::default()
                };
            }
            Err(e) => {
                return VisualOutput {
                    lines: vec![format!("{}Error ejecutando clang: {}{}", fg(ACCENT_ERR), e, RESET)],
                    ok: false,
                    elapsed_ms: t0.elapsed().as_millis() as u64,
                    subtitle: "clang error".into(),
                    ..Default::default()
                };
            }
        }
    }

    let mut rcmd = Command::new(&bin_path);
    rcmd.env("PATH", enriched_path());
    if let Some(d) = cwd.filter(|p| p.is_dir()) {
        rcmd.current_dir(d);
    }
    match run_command_timeout(&mut rcmd, Duration::from_secs(3)) {
        Ok(out) => {
            let stdout = String::from_utf8_lossy(&out.stdout);
            let stderr = String::from_utf8_lossy(&out.stderr);
            let mut lines = parse_splot_output(&stdout, width.max(28));
            if !stderr.trim().is_empty() {
                lines.push(String::new());
                lines.push(format!("{}── stderr ──{}", fg(ACCENT_ERR), RESET));
                for l in stderr.lines().take(30) {
                    lines.push(format!("{}{}{}", fg(ACCENT_ERR), l, RESET));
                }
            }
            let ok = out.status.success();
            let subtitle = if ok {
                "clang · OK".to_string()
            } else {
                format!("exit {}", out.status.code().unwrap_or(-1))
            };
            VisualOutput {
                lines,
                images: Vec::new(),
                elapsed_ms: t0.elapsed().as_millis() as u64,
                ok,
                subtitle,
            }
        }
        Err(e) => VisualOutput {
            lines: vec![
                format!("{}{}⏱ Timeout (>3s): posible bucle infinito{}", BOLD, fg(ACCENT_ERR), RESET),
                format!("{}{}{}", fg(FG_MUTED), e, RESET),
            ],
            ok: false,
            elapsed_ms: t0.elapsed().as_millis() as u64,
            subtitle: "timeout".into(),
            ..Default::default()
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_c_flowchart() {
        let code = r#"
int fib(int n) {
    if (n <= 1) {
        return n;
    } else {
        int a = 0;
        for (int i = 0; i < n; i++) {
            a = a + i;
        }
        return a;
    }
}
"#;
        let lines = build_c_flowchart(code, 60);
        let j = lines.join("\n");
        assert!(j.contains("int fib(int n)"));
        assert!(j.contains("◇ if"));
        assert!(j.contains("↻ for"));
        assert!(j.contains("return"));
    }

    #[test]
    fn test_c_run_with_splot() {
        let code = r#"
#include "splot.h"
#include <math.h>
int main(void) {
    double x[16], y[16];
    for (int i = 0; i < 16; i++) { x[i] = i * 0.4; y[i] = sin(x[i]); }
    splot_line("sin(x)", x, y, 16);
    splot_table_begin("Datos", "i,val");
    splot_table_row("0,0.0");
    splot_table_row("1,0.389");
    splot_table_end();
    printf("hecho\n");
    return 0;
}
"#;
        let res = run_c_code(code, None, 60);
        assert!(res.ok, "{}", res.lines.join("\n"));
        let j = res.lines.join("\n");
        assert!(j.contains("sin(x)"));
        assert!(j.contains('┌'));
        assert!(j.contains("hecho"));
    }

    #[test]
    fn test_c_infinite_loop_timeout() {
        let code = "int main(void) { while (1) {} return 0; }";
        let res = run_c_code(code, None, 60);
        assert!(!res.ok);
        assert!(res.lines.join("\n").contains("Timeout"));
    }
}
