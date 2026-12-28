use unicode_width::UnicodeWidthChar;

pub const RESET: &str = "\x1b[0m";
pub const BOLD: &str = "\x1b[1m";
pub const DEFAULT_BG: &str = "\x1b[49m";

// Sequoia Monochrome Light palette (matched to sequoia-finder & kitty)
pub const BG_CARD: &str = "#f5f6fa";
pub const BG_SELECTED: &str = "#d5d5df";
pub const BG_MODAL: &str = "#f7f8fb";
pub const BG_HEADER: &str = "#e6e7ee";

pub const FG_PRIMARY: &str = "#282930";
pub const FG_SECONDARY: &str = "#454752";
pub const FG_MUTED: &str = "#5f6370";
pub const FG_FAINT: &str = "#8b8f9c";

pub const BORDER_SUBTLE: &str = "#c9cbd6";
pub const BORDER_ACTIVE: &str = "#282930";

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
    let target = width.saturating_sub(1);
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
    if width >= 1 {
        out.push('…');
    }
    if had_ansi {
        out.push_str(RESET);
    }
    out
}

pub fn pad_vis(text: &str, width: usize) -> String {
    let t = truncate_vis(text, width);
    let dw = display_width(&t);
    if dw >= width {
        t
    } else {
        format!("{}{}", t, " ".repeat(width - dw))
    }
}

pub fn pad_vis_center(text: &str, width: usize) -> String {
    let t = truncate_vis(text, width);
    let dw = display_width(&t);
    if dw >= width {
        return t;
    }
    let pad = width - dw;
    let left = pad / 2;
    let right = pad - left;
    format!("{}{}{}", " ".repeat(left), t, " ".repeat(right))
}

pub fn wrap_text(text: &str, max_width: usize) -> Vec<String> {
    if max_width < 8 {
        return vec![text.to_string()];
    }
    let mut out = Vec::new();
    for raw_line in text.lines() {
        if raw_line.trim().is_empty() {
            out.push(String::new());
            continue;
        }
        let mut cur = String::new();
        let mut cur_w = 0usize;
        for word in raw_line.split_whitespace() {
            let ww = display_width(word);
            if cur_w == 0 {
                if ww <= max_width {
                    cur.push_str(word);
                    cur_w = ww;
                } else {
                    out.push(truncate_vis(word, max_width));
                }
            } else if cur_w + 1 + ww <= max_width {
                cur.push(' ');
                cur.push_str(word);
                cur_w += 1 + ww;
            } else {
                out.push(cur);
                cur = word.to_string();
                cur_w = ww;
            }
        }
        if !cur.is_empty() {
            out.push(cur);
        }
    }
    if out.is_empty() {
        out.push(String::new());
    }
    out
}
