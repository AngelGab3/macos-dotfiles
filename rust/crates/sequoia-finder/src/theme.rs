use chrono::{DateTime, Duration, Local};
use std::path::Path;
use unicode_width::UnicodeWidthChar;

// ── ANSI SGR constants ──────────────────────────────────────────────────────
pub const RESET: &str = "\x1b[0m";
pub const BOLD: &str = "\x1b[1m";
pub const DEFAULT_BG: &str = "\x1b[49m";

// ── Sequoia Monochrome Light palette (matched to kitty/current-theme.conf) ──
pub const BG_CARD: &str = "#f5f6fa";
pub const BG_CARD_ALT: &str = "#e4e6ed";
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

// Native macOS Finder tag colors (com.apple.metadata:_kMDItemUserTags)
pub const FINDER_TAGS: [(&str, i32, &str); 7] = [
    ("Rojo", 6, "#dc2626"),
    ("Naranja", 7, "#ea580c"),
    ("Amarillo", 5, "#ca8a04"),
    ("Verde", 2, "#1e8e4e"),
    ("Azul", 4, "#2563eb"),
    ("Morado", 3, "#7c3aed"),
    ("Gris", 1, "#8b8f9c"),
];

pub fn tag_color_by_index(code: i32) -> &'static str {
    for &(_, c, hex) in &FINDER_TAGS {
        if c == code {
            return hex;
        }
    }
    FG_FAINT
}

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

// ── Unicode / ANSI-aware width utilities ────────────────────────────────────
pub fn char_width(ch: char) -> usize {
    let cp = ch as u32;
    if cp < 32 || (0x7F..0xA0).contains(&cp) {
        return 0;
    }
    // Nerd Font Private Use Areas render as single-cell icons in JetBrainsMono Nerd Font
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

// ── Nerd Font icons (JetBrainsMono Nerd Font) ───────────────────────────────
pub fn icon_for_entry(
    path: &Path,
    is_dir: bool,
    is_git: bool,
    has_tex: bool,
) -> (&'static str, &'static str) {
    let name_low = path
        .file_name()
        .map(|s| s.to_string_lossy().to_lowercase())
        .unwrap_or_default();

    if is_dir {
        if is_git {
            return ("\u{e5fb}", FG_PRIMARY);
        }
        if has_tex {
            return ("\u{e69b}", ACCENT_AHEAD);
        }
        return match name_low.as_str() {
            "desktop" => ("\u{f108}", FG_SECONDARY),
            "documents" => ("\u{f07c}", FG_SECONDARY),
            "downloads" => ("\u{f019}", ACCENT_AHEAD),
            "pictures" => ("\u{f03e}", FG_SECONDARY),
            "music" => ("\u{f001}", FG_SECONDARY),
            "movies" => ("\u{f03d}", FG_SECONDARY),
            "notes" | "my_notes" => ("\u{f249}", FG_SECONDARY),
            "scripts" => ("\u{f120}", FG_SECONDARY),
            ".config" | "config" => ("\u{e5fc}", FG_SECONDARY),
            "library" => ("\u{f02d}", FG_MUTED),
            "applications" => ("\u{f179}", FG_SECONDARY),
            "piano-studio" => ("\u{f001}", FG_SECONDARY),
            "3d_modeling" => ("\u{f1b2}", FG_SECONDARY),
            "geometry_and_physics" | "geometry_and_physics " => ("\u{f1ec}", ACCENT_AHEAD),
            "study_app" => ("\u{f19d}", ACCENT_AHEAD),
            "linux" => ("\u{f17c}", FG_PRIMARY),
            _ => ("\u{f07b}", FG_SECONDARY),
        };
    }

    match name_low.as_str() {
        "makefile" | "cmakelists.txt" => return ("\u{e615}", FG_SECONDARY),
        "dockerfile" | ".dockerignore" => return ("\u{f308}", ACCENT_AHEAD),
        "license" | "license.md" | "license.txt" => return ("\u{f0e3}", FG_MUTED),
        "readme.md" => return ("\u{f48a}", FG_PRIMARY),
        _ if name_low.starts_with(".git") => return ("\u{f1d3}", ACCENT_DIRTY),
        _ => {}
    }

    let ext = path
        .extension()
        .map(|s| format!(".{}", s.to_string_lossy().to_lowercase()))
        .unwrap_or_default();

    match ext.as_str() {
        ".tex" | ".ltx" => ("\u{e69b}", ACCENT_AHEAD),
        ".bib" => ("\u{f02d}", ACCENT_AHEAD),
        ".cls" | ".sty" => ("\u{e69b}", FG_SECONDARY),
        ".pdf" => ("\u{f1c1}", ACCENT_ERR),
        ".py" => ("\u{e73c}", FG_PRIMARY),
        ".lua" => ("\u{e620}", ACCENT_AHEAD),
        ".js" | ".mjs" | ".cjs" => ("\u{e74e}", ACCENT_DIRTY),
        ".jsx" | ".tsx" => ("\u{e7ba}", ACCENT_AHEAD),
        ".ts" => ("\u{e628}", ACCENT_AHEAD),
        ".md" | ".markdown" => ("\u{f48a}", FG_PRIMARY),
        ".txt" => ("\u{f15c}", FG_MUTED),
        ".json" => ("\u{e60b}", FG_SECONDARY),
        ".toml" | ".yaml" | ".yml" => ("\u{e615}", FG_SECONDARY),
        ".ini" | ".conf" => ("\u{e615}", FG_MUTED),
        ".sh" | ".bash" | ".zsh" | ".fish" => ("\u{e795}", ACCENT_CLEAN),
        ".c" => ("\u{e61e}", ACCENT_AHEAD),
        ".h" => ("\u{e61e}", FG_MUTED),
        ".cpp" => ("\u{e61d}", ACCENT_AHEAD),
        ".hpp" => ("\u{e61d}", FG_MUTED),
        ".rs" => ("\u{e7a8}", ACCENT_DIRTY),
        ".go" => ("\u{e626}", ACCENT_AHEAD),
        ".swift" => ("\u{e755}", ACCENT_DIRTY),
        ".html" => ("\u{e736}", ACCENT_DIRTY),
        ".css" | ".scss" => ("\u{e749}", ACCENT_AHEAD),
        ".sql" => ("\u{f1c0}", FG_SECONDARY),
        ".csv" | ".xlsx" => ("\u{f1c3}", ACCENT_CLEAN),
        ".docx" => ("\u{f1c2}", ACCENT_AHEAD),
        ".pptx" => ("\u{f1c4}", ACCENT_DIRTY),
        ".typ" => ("\u{f15c}", ACCENT_AHEAD),
        ".svg" => ("\u{f1c5}", ACCENT_AHEAD),
        ".png" | ".jpg" | ".jpeg" | ".webp" | ".heic" | ".gif" | ".bmp" | ".tiff" => {
            ("\u{f1c5}", FG_SECONDARY)
        }
        ".mp3" | ".wav" | ".m4a" | ".flac" | ".opus" | ".ogg" | ".aac" => {
            ("\u{f1c7}", FG_SECONDARY)
        }
        ".mp4" | ".mov" | ".mkv" | ".webm" => ("\u{f1c8}", FG_SECONDARY),
        ".zip" | ".tar" | ".gz" | ".xz" | ".7z" => ("\u{f1c6}", ACCENT_DIRTY),
        ".dmg" => ("\u{f0a0}", FG_SECONDARY),
        _ => ("\u{f15b}", FG_MUTED),
    }
}

pub fn format_size(num_bytes: u64) -> String {
    if num_bytes < 1024 {
        return format!("{} B", num_bytes);
    }
    let mut val = num_bytes as f64;
    for unit in ["KB", "MB", "GB", "TB"] {
        val /= 1024.0;
        if val < 100.0 || unit == "TB" {
            return if val >= 10.0 {
                format!("{:.0} {}", val, unit)
            } else {
                format!("{:.1} {}", val, unit)
            };
        }
    }
    format!("{:.1} TB", val)
}

pub fn format_mtime(ts: f64) -> String {
    let secs = ts as i64;
    let Some(dt_utc) = DateTime::from_timestamp(secs, 0) else {
        return "—".to_string();
    };
    let dt = dt_utc.with_timezone(&Local);
    let now = Local::now();
    if dt.date_naive() == now.date_naive() {
        return dt.format("Hoy %H:%M").to_string();
    }
    if dt.date_naive() == now.date_naive() - Duration::days(1) {
        return dt.format("Ayer %H:%M").to_string();
    }
    if dt.format("%Y").to_string() == now.format("%Y").to_string() {
        return dt.format("%d/%m %H:%M").to_string();
    }
    dt.format("%d/%m/%Y").to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_display_width_ansi_and_pua() {
        let styled = format!("{}{}\u{f07c} Hola{}", BOLD, fg(FG_PRIMARY), RESET);
        assert_eq!(display_width(&styled), 6);
        assert_eq!(display_width(&truncate_vis(&styled, 4)), 4);
        assert_eq!(display_width(&pad_vis(&styled, 10)), 10);
    }

    #[test]
    fn test_format_size() {
        assert_eq!(format_size(512), "512 B");
        assert_eq!(format_size(1536), "1.5 KB");
        assert_eq!(format_size(15 * 1024), "15 KB");
    }
}
