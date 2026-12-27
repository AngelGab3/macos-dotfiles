use base64::Engine;
use std::collections::HashMap;
use std::fs;
use std::io::Read;
use std::path::Path;
use unicode_width::UnicodeWidthChar;

// ── ANSI SGR constants ──────────────────────────────────────────────────────
pub const RESET: &str = "\x1b[0m";
pub const BOLD: &str = "\x1b[1m";
pub const ITALIC: &str = "\x1b[3m";
pub const UNDERLINE: &str = "\x1b[4m";
pub const STRIKE: &str = "\x1b[9m";

// ── Sequoia Monochrome Light palette ──────────────────────────────────────
pub const BG_CARD_ALT: &str = "#e4e6ed";
pub const BG_HEADER: &str = "#e6e7ee";
pub const BG_HIGHLIGHT: &str = "#fde68a";

pub const FG_PRIMARY: &str = "#282930";
pub const FG_SECONDARY: &str = "#454752";
pub const FG_MUTED: &str = "#5f6370";
pub const FG_FAINT: &str = "#8b8f9c";

pub const BORDER_SUBTLE: &str = "#c9cbd6";

pub const ACCENT_CLEAN: &str = "#1e6f49";
pub const ACCENT_DIRTY: &str = "#9a5b13";
pub const ACCENT_AHEAD: &str = "#2b5b84";
pub const ACCENT_ERR: &str = "#b42318";

fn parse_hex(color: &str) -> (u8, u8, u8) {
    let h = color.trim_start_matches('#');
    if h.len() != 6 {
        return (40, 41, 48);
    }
    let r = u8::from_str_radix(&h[0..2], 16).unwrap_or(40);
    let g = u8::from_str_radix(&h[2..4], 16).unwrap_or(41);
    let b = u8::from_str_radix(&h[4..6], 16).unwrap_or(48);
    (r, g, b)
}

pub fn fg(color: &str) -> String {
    let (r, g, b) = parse_hex(color);
    format!("\x1b[38;2;{};{};{}m", r, g, b)
}

pub fn bg(color: &str) -> String {
    let (r, g, b) = parse_hex(color);
    format!("\x1b[48;2;{};{};{}m", r, g, b)
}

pub fn char_width(ch: char) -> usize {
    let cp = ch as u32;
    if cp < 32 || (0x7F..0xA0).contains(&cp) {
        return 0;
    }
    if (0xE000..=0xF8FF).contains(&cp)
        || (0xF0000..=0xFFFFD).contains(&cp)
        || (0x100000..=0x10FFFD).contains(&cp)
    {
        return 1;
    }
    ch.width().unwrap_or(0)
}

fn ansi_seq_len(s: &str) -> usize {
    let bytes = s.as_bytes();
    if bytes.is_empty() || bytes[0] != 0x1b {
        return 0;
    }
    if bytes.len() >= 2 && bytes[1] == b'[' {
        let mut i = 2;
        while i < bytes.len() {
            let b = bytes[i];
            if b.is_ascii_alphabetic() {
                return i + 1;
            }
            if !(b.is_ascii_digit() || b == b';' || b == b'?') {
                return 0;
            }
            i += 1;
        }
    } else if bytes.len() >= 3 && bytes[1] == b'_' && bytes[2] == b'G' {
        let mut i = 3;
        while i + 1 < bytes.len() {
            if bytes[i] == 0x1b && bytes[i + 1] == b'\\' {
                return i + 2;
            }
            i += 1;
        }
    }
    0
}

pub fn display_width(text: &str) -> usize {
    let mut w = 0usize;
    let mut i = 0usize;
    let bytes = text.as_bytes();
    while i < bytes.len() {
        if bytes[i] == 0x1b {
            let skip = ansi_seq_len(&text[i..]);
            if skip > 0 {
                i += skip;
                continue;
            }
        }
        let ch = text[i..].chars().next().unwrap();
        w += char_width(ch);
        i += ch.len_utf8();
    }
    w
}

pub fn truncate_vis(text: &str, width: usize) -> String {
    if width == 0 {
        return String::new();
    }
    if display_width(text) <= width {
        return text.to_string();
    }
    let ellipsis = '…';
    let ew = char_width(ellipsis);
    let target = width.saturating_sub(ew);
    let mut out = String::with_capacity(text.len());
    let mut cur = 0usize;
    let mut i = 0usize;
    let mut had_ansi = false;
    let bytes = text.as_bytes();
    while i < bytes.len() {
        if bytes[i] == 0x1b {
            let skip = ansi_seq_len(&text[i..]);
            if skip > 0 {
                out.push_str(&text[i..i + skip]);
                had_ansi = true;
                i += skip;
                continue;
            }
        }
        let ch = text[i..].chars().next().unwrap();
        let cw = char_width(ch);
        if cur + cw > target {
            break;
        }
        out.push(ch);
        cur += cw;
        i += ch.len_utf8();
    }
    if width >= ew {
        out.push(ellipsis);
    }
    if had_ansi {
        out.push_str(RESET);
    }
    out
}

pub fn pad_vis(text: &str, width: usize) -> String {
    pad_vis_align(text, width, "left")
}

pub fn pad_vis_align(text: &str, width: usize, align: &str) -> String {
    if width == 0 {
        return String::new();
    }
    let clipped = truncate_vis(text, width);
    let dw = display_width(&clipped);
    let pad = width.saturating_sub(dw);
    match align {
        "right" => format!("{}{}", " ".repeat(pad), clipped),
        "center" => {
            let left = pad / 2;
            let right = pad - left;
            format!("{}{}{}", " ".repeat(left), clipped, " ".repeat(right))
        }
        _ => format!("{}{}", clipped, " ".repeat(pad)),
    }
}

// ── ANSI-aware cursor word highlighter (SyncTeX-like feedback) ──────────────
pub fn highlight_word_occurrence_in_ansi(
    styled: &str,
    word: &str,
    target_occ: Option<usize>,
    seen_before: usize,
) -> (String, usize) {
    let target: Vec<char> = word
        .trim()
        .chars()
        .flat_map(|c| c.to_lowercase())
        .collect();
    if target.is_empty() || !target.iter().any(|c| c.is_alphanumeric()) {
        return (styled.to_string(), 0);
    }

    // Extract (visible_char, active_sgr_before_char) pairs
    let mut chars: Vec<(char, String)> = Vec::new();
    let mut active_sgr = String::new();
    let mut i = 0usize;
    let bytes = styled.as_bytes();
    while i < bytes.len() {
        if bytes[i] == 0x1b {
            let skip = ansi_seq_len(&styled[i..]);
            if skip > 0 {
                let seq = &styled[i..i + skip];
                if seq == RESET {
                    active_sgr.clear();
                } else {
                    active_sgr.push_str(seq);
                }
                i += skip;
                continue;
            }
        }
        let ch = styled[i..].chars().next().unwrap();
        chars.push((ch, active_sgr.clone()));
        i += ch.len_utf8();
    }
    if chars.is_empty() {
        return (styled.to_string(), 0);
    }

    // Build lowercase mapping from visible char index
    let mut lower_chars: Vec<char> = Vec::with_capacity(chars.len());
    let mut lower_to_orig: Vec<usize> = Vec::with_capacity(chars.len());
    for (orig_idx, (ch, _)) in chars.iter().enumerate() {
        for lc in ch.to_lowercase() {
            lower_chars.push(lc);
            lower_to_orig.push(orig_idx);
        }
    }

    let is_word_ch = |c: char| c.is_alphanumeric() || c == '_';
    let mut hl_mask = vec![false; chars.len()];
    let tlen = target.len();
    let mut pos = 0usize;
    let mut match_count = 0usize;
    let mut found_any = false;
    while pos + tlen <= lower_chars.len() {
        if lower_chars[pos..pos + tlen] == target[..] {
            let start_orig = lower_to_orig[pos];
            let end_orig = lower_to_orig[pos + tlen - 1];
            let left_ok = start_orig == 0 || !is_word_ch(chars[start_orig - 1].0);
            let right_ok = end_orig + 1 >= chars.len() || !is_word_ch(chars[end_orig + 1].0);
            if left_ok && right_ok {
                let global_idx = seen_before + match_count;
                let should_hl = match target_occ {
                    None => true,
                    Some(t) => global_idx == t,
                };
                if should_hl {
                    for flag in &mut hl_mask[start_orig..=end_orig] {
                        *flag = true;
                    }
                    found_any = true;
                }
                match_count += 1;
            }
            pos += tlen;
        } else {
            pos += 1;
        }
    }

    if !found_any {
        return (styled.to_string(), match_count);
    }

    let hl_style = format!("{}{}{}", bg(BG_HIGHLIGHT), fg(FG_PRIMARY), BOLD);
    let mut out = String::with_capacity(styled.len() + 32);
    let mut cur_sgr = String::new();
    let mut in_hl = false;
    for (idx, (ch, sgr)) in chars.iter().enumerate() {
        if hl_mask[idx] {
            if !in_hl {
                out.push_str(RESET);
                out.push_str(&hl_style);
                in_hl = true;
            }
            out.push(*ch);
        } else {
            if in_hl {
                out.push_str(RESET);
                out.push_str(sgr);
                cur_sgr = sgr.clone();
                in_hl = false;
            } else if &cur_sgr != sgr {
                out.push_str(RESET);
                out.push_str(sgr);
                cur_sgr = sgr.clone();
            }
            out.push(*ch);
        }
    }
    out.push_str(RESET);
    (out, match_count)
}

#[allow(dead_code)]
pub fn highlight_word_in_ansi(styled: &str, word: &str) -> String {
    highlight_word_occurrence_in_ansi(styled, word, None, 0).0
}

// ── Shared Unicode Table Renderer (Pandas + C splot.h) ──────────────────────
pub fn render_unicode_table(
    headers: &[String],
    types: &[String],
    rows: &[Vec<String>],
    sparklines: &HashMap<String, String>,
    max_w: usize,
) -> Vec<String> {
    if headers.is_empty() && rows.is_empty() {
        return Vec::new();
    }
    let ncols = headers
        .len()
        .max(rows.iter().map(|r| r.len()).max().unwrap_or(0))
        .max(1);
    let mut col_w = vec![3usize; ncols];
    for (ci, h) in headers.iter().enumerate() {
        col_w[ci] = col_w[ci].max(display_width(h));
    }
    for (ci, t) in types.iter().enumerate() {
        if ci < ncols {
            col_w[ci] = col_w[ci].max(display_width(t));
        }
    }
    for (ci, h) in headers.iter().enumerate() {
        if let Some(sp) = sparklines.get(h) {
            col_w[ci] = col_w[ci].max(display_width(sp));
        }
    }
    for row in rows {
        for (ci, cell) in row.iter().enumerate() {
            if ci < ncols {
                col_w[ci] = col_w[ci].max(display_width(cell));
            }
        }
    }

    let overhead = ncols * 3 + 1;
    let avail = max_w.saturating_sub(overhead).max(ncols * 3);
    let total: usize = col_w.iter().sum();
    if total > avail {
        let scale = avail as f64 / total as f64;
        for w in &mut col_w {
            *w = ((*w as f64 * scale).floor() as usize).max(3);
        }
        let mut sum: usize = col_w.iter().sum();
        while sum > avail {
            if let Some(m) = col_w.iter_mut().max() {
                if *m > 3 {
                    *m -= 1;
                    sum -= 1;
                } else {
                    break;
                }
            }
        }
    }

    let bcol = fg(BORDER_SUBTLE);
    let border = |l: &str, m: &str, r: &str| -> String {
        let mut s = format!("{}{}", bcol, l);
        for (i, &w) in col_w.iter().enumerate() {
            if i > 0 {
                s.push_str(m);
            }
            s.push_str(&"─".repeat(w + 2));
        }
        s.push_str(r);
        s.push_str(RESET);
        s
    };

    let mut out = Vec::new();
    out.push(border("┌", "┬", "┐"));

    if !headers.is_empty() {
        let mut line = String::new();
        for (ci, &w) in col_w.iter().enumerate() {
            let h = headers.get(ci).map(|s| s.as_str()).unwrap_or("");
            let cell = format!("{}{}{}{}", BOLD, fg(FG_PRIMARY), h, RESET);
            line.push_str(&format!("{}│{} {} ", bcol, RESET, pad_vis(&cell, w)));
        }
        line.push_str(&format!("{}│{}", bcol, RESET));
        out.push(line);
    }

    if !types.is_empty() {
        let mut line = String::new();
        for (ci, &w) in col_w.iter().enumerate() {
            let t = types.get(ci).map(|s| s.as_str()).unwrap_or("");
            let cell = format!("{}{}{}", fg(FG_FAINT), t, RESET);
            line.push_str(&format!("{}│{} {} ", bcol, RESET, pad_vis(&cell, w)));
        }
        line.push_str(&format!("{}│{}", bcol, RESET));
        out.push(line);
    }

    if !sparklines.is_empty() && !headers.is_empty() {
        let mut line = String::new();
        for (ci, &w) in col_w.iter().enumerate() {
            let h = headers.get(ci).map(|s| s.as_str()).unwrap_or("");
            let sp = sparklines.get(h).map(|s| s.as_str()).unwrap_or("");
            let cell = format!("{}{}{}", fg(ACCENT_AHEAD), sp, RESET);
            line.push_str(&format!("{}│{} {} ", bcol, RESET, pad_vis(&cell, w)));
        }
        line.push_str(&format!("{}│{}", bcol, RESET));
        out.push(line);
    }

    if (!headers.is_empty() || !types.is_empty() || !sparklines.is_empty()) && !rows.is_empty() {
        out.push(border("├", "┼", "┤"));
    }

    for row in rows {
        let mut line = String::new();
        for (ci, &w) in col_w.iter().enumerate() {
            let val = row.get(ci).map(|s| s.as_str()).unwrap_or("");
            let color = if val == "NaN" {
                ACCENT_DIRTY
            } else {
                FG_SECONDARY
            };
            let cell = format!("{}{}{}", fg(color), val, RESET);
            line.push_str(&format!("{}│{} {} ", bcol, RESET, pad_vis(&cell, w)));
        }
        line.push_str(&format!("{}│{}", bcol, RESET));
        out.push(line);
    }

    out.push(border("└", "┴", "┘"));
    out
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_highlight_word_in_ansi() {
        let styled = format!("{}Simetría y clase la geometría{}", fg(FG_PRIMARY), RESET);
        let hl = highlight_word_in_ansi(&styled, "geometría");
        assert!(hl.contains("\x1b[48;2;253;230;138m"), "expected highlight bg: {:?}", hl);
        // Should not highlight partial "la" inside "clase"
        let hl_la = highlight_word_in_ansi(&styled, "la");
        let strip_re_str = hl_la
            .replace(&format!("{}{}{}", bg(BG_HIGHLIGHT), fg(FG_PRIMARY), BOLD), "[HL]")
            .replace(RESET, "");
        assert!(strip_re_str.contains("clase [HL]"), "got: {}", strip_re_str);
    }

    #[test]
    fn test_highlight_specific_occurrence() {
        let marker = format!("{}{}{}", bg(BG_HIGHLIGHT), fg(FG_PRIMARY), BOLD);
        let line1 = format!("{}edit or compile;{}", fg(FG_PRIMARY), RESET);
        let line2 = format!("{}TeX Live or MiKTeX; or online{}", fg(FG_PRIMARY), RESET);

        // Target the 2nd "or" (index 1), which is the 1st "or" on line2
        let (r1, c1) = highlight_word_occurrence_in_ansi(&line1, "or", Some(1), 0);
        assert_eq!(c1, 1);
        assert!(!r1.contains(&marker), "line1 should not be highlighted: {}", r1);

        let (r2, c2) = highlight_word_occurrence_in_ansi(&line2, "or", Some(1), c1);
        assert_eq!(c2, 2);
        let norm2 = r2
            .replace(&marker, "[HL]")
            .replace(&fg(FG_PRIMARY), "")
            .replace(RESET, "");
        assert_eq!(
            norm2,
            "TeX Live [HL]or MiKTeX; or online",
            "only 2nd 'or' should be highlighted"
        );
    }
}
