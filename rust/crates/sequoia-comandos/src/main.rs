mod catalog;

use catalog::{
    build_catalog, save_custom_items, short_cat, Item, ALL_CATEGORY, BASE_CATEGORIES,
    CUSTOM_CATEGORY,
};
use sequoia_core::config::{expand_path, shorten_home};
use sequoia_core::macos::{enriched_path, run_command_timeout};
use std::collections::{BTreeMap, VecDeque};
use std::env;
use std::fs;
use std::io::{self, Write};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;
use unicode_normalization::UnicodeNormalization;
use unicode_width::UnicodeWidthChar;

const RESET: &str = "\x1b[0m";
const BOLD: &str = "\x1b[1m";
const REVERSE: &str = "\x1b[7m";
const FG_PRIMARY: &str = "\x1b[38;2;40;41;48m";
const FG_ACCENT: &str = "\x1b[38;2;43;91;132m";
const FG_KEY: &str = "\x1b[1;38;2;124;58;237m";
const FG_RUN: &str = "\x1b[1;38;2;180;35;24m";

fn normalize(text: &str) -> String {
    text.to_lowercase()
        .nfd()
        .filter(|c| !unicode_normalization::char::is_combining_mark(*c))
        .collect()
}

fn vis_width(s: &str) -> usize {
    s.chars().map(|c| c.width().unwrap_or(0)).sum()
}

fn truncate_plain(s: &str, max_w: usize) -> String {
    if max_w == 0 {
        return String::new();
    }
    if vis_width(s) <= max_w {
        return s.to_string();
    }
    let mut out = String::new();
    let mut w = 0usize;
    let target = max_w.saturating_sub(1);
    for ch in s.chars() {
        let cw = ch.width().unwrap_or(0);
        if w + cw > target {
            break;
        }
        out.push(ch);
        w += cw;
    }
    out.push('…');
    out
}

fn pad_plain(s: &str, width: usize) -> String {
    let t = truncate_plain(s, width);
    let pad = width.saturating_sub(vis_width(&t));
    format!("{}{}", t, " ".repeat(pad))
}

fn wrap_text(text: &str, width: usize, max_lines: usize) -> Vec<String> {
    if width <= 4 || max_lines == 0 {
        return Vec::new();
    }
    let words: Vec<&str> = text.split_whitespace().collect();
    if words.is_empty() {
        return Vec::new();
    }
    let mut lines = Vec::new();
    let mut cur = words[0].to_string();
    for w in &words[1..] {
        if vis_width(&cur) + 1 + vis_width(w) <= width {
            cur.push(' ');
            cur.push_str(w);
        } else {
            lines.push(cur);
            cur = (*w).to_string();
            if lines.len() >= max_lines {
                break;
            }
        }
    }
    if lines.len() < max_lines {
        lines.push(cur);
    } else if lines.len() == max_lines && lines.last().map(|s| s.as_str()) != Some(cur.as_str()) {
        if let Some(last) = lines.last_mut() {
            *last = truncate_plain(last, width);
        }
    }
    lines.truncate(max_lines);
    lines
}

fn shlex_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

fn copy_to_clipboard(text: &str) -> (bool, String) {
    match Command::new("pbcopy")
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
    {
        Ok(mut child) => {
            if let Some(mut stdin) = child.stdin.take() {
                let _ = stdin.write_all(text.as_bytes());
            }
            match child.wait() {
                Ok(st) if st.success() => {
                    let preview = if text.chars().count() <= 44 {
                        text.to_string()
                    } else {
                        format!("{}...", text.chars().take(41).collect::<String>())
                    };
                    (true, format!("✓ Copiado: {}", preview))
                }
                _ => (false, "No se pudo copiar con pbcopy".to_string()),
            }
        }
        Err(e) => (false, format!("Error pbcopy: {}", e)),
    }
}

fn get_term_size() -> (usize, usize) {
    let mut ws: libc::winsize = unsafe { std::mem::zeroed() };
    let rc = unsafe { libc::ioctl(libc::STDOUT_FILENO, libc::TIOCGWINSZ, &mut ws) };
    if rc == 0 && ws.ws_col > 0 && ws.ws_row > 0 {
        (ws.ws_col as usize, ws.ws_row as usize)
    } else {
        (104, 34)
    }
}

fn set_raw_mode() -> Option<libc::termios> {
    let mut old: libc::termios = unsafe { std::mem::zeroed() };
    if unsafe { libc::tcgetattr(libc::STDIN_FILENO, &mut old) } != 0 {
        return None;
    }
    let mut raw = old;
    unsafe { libc::cfmakeraw(&mut raw) };
    if unsafe { libc::tcsetattr(libc::STDIN_FILENO, libc::TCSADRAIN, &raw) } != 0 {
        return None;
    }
    Some(old)
}

fn restore_term(old: &libc::termios) {
    unsafe {
        libc::tcsetattr(libc::STDIN_FILENO, libc::TCSADRAIN, old);
    }
}

fn parse_keys(data: &[u8]) -> Vec<String> {
    let mut out = Vec::new();
    let mut i = 0usize;
    let n = data.len();
    while i < n {
        let b = data[i];
        if b == 0x1b {
            if i + 1 == n {
                out.push("ESC".into());
                i += 1;
                continue;
            }
            let csi_map: &[(&[u8], &str)] = &[
                (b"\x1b[A", "UP"),
                (b"\x1b[B", "DOWN"),
                (b"\x1b[C", "RIGHT"),
                (b"\x1b[D", "LEFT"),
                (b"\x1bOA", "UP"),
                (b"\x1bOB", "DOWN"),
                (b"\x1bOC", "RIGHT"),
                (b"\x1bOD", "LEFT"),
                (b"\x1b[Z", "BTAB"),
                (b"\x1b[H", "HOME"),
                (b"\x1b[F", "END"),
                (b"\x1b[1~", "HOME"),
                (b"\x1b[4~", "END"),
                (b"\x1b[5~", "PPAGE"),
                (b"\x1b[6~", "NPAGE"),
            ];
            let mut matched = false;
            for &(seq, name) in csi_map {
                if data[i..].starts_with(seq) {
                    out.push(name.into());
                    i += seq.len();
                    matched = true;
                    break;
                }
            }
            if matched {
                continue;
            }
            if i + 1 < n && (data[i + 1] == b'[' || data[i + 1] == b'O') {
                let mut j = i + 2;
                while j < n && !(0x40..=0x7e).contains(&data[j]) {
                    j += 1;
                }
                i = (j + 1).min(n);
                continue;
            }
            out.push("ESC".into());
            i += 1;
            continue;
        }
        match b {
            0x0d | 0x0a => {
                out.push("ENTER".into());
                i += 1;
            }
            0x7f | 0x08 => {
                out.push("BACKSPACE".into());
                i += 1;
            }
            0x09 => {
                out.push("TAB".into());
                i += 1;
            }
            0x03 => {
                out.push("CTRL_C".into());
                i += 1;
            }
            0x20..=0x7e => {
                out.push((b as char).to_string());
                i += 1;
            }
            0x00..=0x1f => {
                i += 1;
            }
            _ => {
                let ln = if (b & 0xe0) == 0xc0 {
                    2
                } else if (b & 0xf0) == 0xe0 {
                    3
                } else if (b & 0xf8) == 0xf0 {
                    4
                } else {
                    i += 1;
                    continue;
                };
                if i + ln <= n {
                    if let Ok(s) = std::str::from_utf8(&data[i..i + ln]) {
                        out.push(s.to_string());
                    }
                    i += ln;
                } else {
                    break;
                }
            }
        }
    }
    out
}

enum KeyPoll {
    Key(String),
    Timeout,
    Eof,
}

struct InputReader {
    queue: VecDeque<String>,
}

impl InputReader {
    fn new() -> Self {
        Self {
            queue: VecDeque::new(),
        }
    }

    fn poll_key(&mut self, timeout_ms: i64) -> KeyPoll {
        if let Some(k) = self.queue.pop_front() {
            return KeyPoll::Key(k);
        }
        let fd = libc::STDIN_FILENO;
        let mut rfds: libc::fd_set = unsafe { std::mem::zeroed() };
        unsafe {
            libc::FD_ZERO(&mut rfds);
            libc::FD_SET(fd, &mut rfds);
        }
        let mut tv = libc::timeval {
            tv_sec: (timeout_ms / 1000) as libc::time_t,
            tv_usec: ((timeout_ms % 1000) * 1000) as libc::suseconds_t,
        };
        let rc = unsafe {
            libc::select(
                fd + 1,
                &mut rfds,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                &mut tv,
            )
        };
        if rc < 0 {
            let err = io::Error::last_os_error();
            if err.raw_os_error() == Some(libc::EINTR) {
                return KeyPoll::Timeout;
            }
            return KeyPoll::Eof;
        }
        if rc == 0 {
            return KeyPoll::Timeout;
        }
        let mut b = [0u8; 512];
        let n = unsafe { libc::read(fd, b.as_mut_ptr() as *mut libc::c_void, b.len()) };
        if n <= 0 {
            return KeyPoll::Eof;
        }
        for k in parse_keys(&b[..n as usize]) {
            self.queue.push_back(k);
        }
        match self.queue.pop_front() {
            Some(k) => KeyPoll::Key(k),
            None => KeyPoll::Timeout,
        }
    }

    fn read_key_blocking(&mut self) -> Option<String> {
        loop {
            match self.poll_key(250) {
                KeyPoll::Key(k) => return Some(k),
                KeyPoll::Timeout => continue,
                KeyPoll::Eof => return None,
            }
        }
    }
}

struct App {
    all_items: Vec<Item>,
    filtered_indices: Vec<usize>,
    query: String,
    searching: bool,
    cat_index: usize,
    selected: usize,
    scroll: usize,
    status_msg: String,
    status_is_err: bool,
    old_termios: Option<libc::termios>,
    input: InputReader,
}

impl App {
    fn new(initial_query: String) -> Self {
        let mut app = Self {
            all_items: build_catalog(),
            filtered_indices: Vec::new(),
            query: initial_query,
            searching: false,
            cat_index: 0,
            selected: 0,
            scroll: 0,
            status_msg: String::new(),
            status_is_err: false,
            old_termios: None,
            input: InputReader::new(),
        };
        app.apply_filter();
        app
    }

    fn categories(&self) -> Vec<&'static str> {
        let mut cats = vec![ALL_CATEGORY];
        cats.extend_from_slice(BASE_CATEGORIES);
        let has_custom = self
            .all_items
            .iter()
            .any(|it| it.custom || it.category == CUSTOM_CATEGORY);
        if has_custom {
            cats.push(CUSTOM_CATEGORY);
        }
        cats
    }

    fn apply_filter(&mut self) {
        let cats = self.categories();
        if self.cat_index >= cats.len() {
            self.cat_index = 0;
        }
        let active_cat = cats[self.cat_index];
        let q_norm = normalize(self.query.trim());
        let tokens: Vec<&str> = q_norm.split_whitespace().collect();

        let mut out = Vec::new();
        for (i, it) in self.all_items.iter().enumerate() {
            if active_cat != ALL_CATEGORY {
                if active_cat == CUSTOM_CATEGORY {
                    if !it.custom && it.category != CUSTOM_CATEGORY {
                        continue;
                    }
                } else if it.category != active_cat {
                    continue;
                }
            }
            if !tokens.is_empty() {
                let hay = normalize(&format!(
                    "{} {} {} {} {} {}",
                    it.keys, it.title, it.desc, it.note, it.category, it.run_cmd
                ));
                if !tokens.iter().all(|tok| hay.contains(tok)) {
                    continue;
                }
            }
            out.push(i);
        }
        self.filtered_indices = out;
        if self.filtered_indices.is_empty() {
            self.selected = 0;
            self.scroll = 0;
        } else {
            self.selected = self.selected.min(self.filtered_indices.len() - 1);
        }
    }

    fn current_item(&self) -> Option<&Item> {
        self.filtered_indices
            .get(self.selected)
            .and_then(|&idx| self.all_items.get(idx))
    }

    fn is_gallery_mode(&self, max_x: usize) -> bool {
        if max_x < 72 {
            return false;
        }
        let cats = self.categories();
        if cats[self.cat_index] == "Python & C" {
            return true;
        }
        self.current_item()
            .map(|c| !c.example.is_empty())
            .unwrap_or(false)
    }

    fn list_bounds(&self, max_y: usize, gallery: bool) -> (usize, usize, usize) {
        let list_top = 4usize;
        if gallery {
            let detail_top = max_y.saturating_sub(1);
            let list_height = detail_top.saturating_sub(list_top).max(1);
            return (list_top, list_height, detail_top);
        }
        let detail_height = if max_y >= 16 {
            5
        } else if max_y >= 11 {
            3
        } else {
            1
        };
        let detail_top = max_y
            .saturating_sub(1 + detail_height)
            .max(list_top + 1);
        let list_height = detail_top.saturating_sub(list_top).max(1);
        (list_top, list_height, detail_top)
    }

    fn set_status(&mut self, msg: impl Into<String>, err: bool) {
        self.status_msg = msg.into();
        self.status_is_err = err;
    }

    fn render_to_str(&mut self, max_x: usize, max_y: usize) -> String {
        let mut out = String::with_capacity(max_x * max_y * 2);
        out.push_str("\x1b[?2026h\x1b[2J\x1b[H");
        if max_y < 8 || max_x < 30 {
            out.push_str(&format!(
                "{}Ventana muy pequeña. Amplía la terminal.{}\x1b[?2026l",
                FG_RUN, RESET
            ));
            return out;
        }

        let put = |buf: &mut String, y: usize, x: usize, txt: &str, style: &str| {
            if y >= max_y || x >= max_x {
                return;
            }
            let avail = max_x.saturating_sub(x);
            if avail == 0 {
                return;
            }
            let clipped = truncate_plain(txt, avail);
            buf.push_str(&format!("\x1b[{};{}H{}{}{}", y + 1, x + 1, style, clipped, RESET));
        };

        let cats = self.categories();
        let total = self.all_items.len();
        let shown = self.filtered_indices.len();

        // Row 0: header
        let title = " Comandos & Atajos · macOS ";
        let counter = format!(" {}/{} ", shown, total);
        let cwd = env::current_dir()
            .map(|p| shorten_home(&p))
            .unwrap_or_else(|_| "~".into());
        let mid_avail = max_x.saturating_sub(vis_width(title) + vis_width(&counter) + 4);
        let cwd_disp = if vis_width(&cwd) <= mid_avail {
            cwd
        } else if mid_avail > 1 {
            let chars: Vec<char> = cwd.chars().collect();
            let take = mid_avail - 1;
            let tail: String = chars[chars.len().saturating_sub(take)..].iter().collect();
            format!("…{}", tail)
        } else {
            String::new()
        };
        put(&mut out, 0, 0, &" ".repeat(max_x), REVERSE);
        put(&mut out, 0, 0, title, &format!("{}{}", REVERSE, BOLD));
        if !cwd_disp.is_empty() {
            put(&mut out, 0, vis_width(title) + 1, &cwd_disp, REVERSE);
        }
        put(
            &mut out,
            0,
            max_x.saturating_sub(vis_width(&counter)),
            &counter,
            &format!("{}{}", REVERSE, BOLD),
        );

        // Row 1: category tabs
        let tab_labels: Vec<String> = cats
            .iter()
            .enumerate()
            .map(|(i, c)| format!(" {}:{} ", i, short_cat(c)))
            .collect();
        let max_tabs_w = max_x.saturating_sub(3).max(10);
        let mut start_idx = 0usize;
        while start_idx < self.cat_index {
            let span: usize = tab_labels[start_idx..=self.cat_index]
                .iter()
                .map(|s| vis_width(s))
                .sum();
            if span <= max_tabs_w {
                break;
            }
            start_idx += 1;
        }
        let mut x = 1usize;
        if start_idx > 0 {
            put(&mut out, 1, 0, "‹", FG_ACCENT);
        }
        for (idx, lbl) in tab_labels.iter().enumerate().take(cats.len()).skip(start_idx) {
            let lw = vis_width(lbl);
            if x + lw >= max_x.saturating_sub(1) {
                put(&mut out, 1, max_x.saturating_sub(2), "›", FG_ACCENT);
                break;
            }
            if idx == self.cat_index {
                put(&mut out, 1, x, lbl, &format!("{}{}", REVERSE, BOLD));
            } else {
                put(&mut out, 1, x, lbl, FG_ACCENT);
            }
            x += lw;
        }

        // Row 2: search bar
        let prefix = " Buscar (/): ";
        let search_style = if self.searching { FG_KEY } else { FG_ACCENT };
        put(&mut out, 2, 0, prefix, search_style);
        if self.query.is_empty() && !self.searching {
            put(
                &mut out,
                2,
                vis_width(prefix),
                "escribe / para filtrar (ej. carpeta, dividir, wifi, git)",
                FG_ACCENT,
            );
        } else {
            let q = format!("{}{}", self.query, if self.searching { "▌" } else { "" });
            put(
                &mut out,
                2,
                vis_width(prefix),
                &q,
                &format!("{}{}", FG_PRIMARY, BOLD),
            );
        }

        // Row 3: divider
        put(&mut out, 3, 0, &"─".repeat(max_x), FG_ACCENT);

        let gallery = self.is_gallery_mode(max_x);
        let (list_top, list_height, detail_top) = self.list_bounds(max_y, gallery);
        if self.selected < self.scroll {
            self.scroll = self.selected;
        } else if self.selected >= self.scroll + list_height {
            self.scroll = self.selected + 1 - list_height;
        }
        self.scroll = self.scroll.min(shown.saturating_sub(list_height));

        if gallery {
            let left_w = ((max_x as f64 * 0.40) as usize).clamp(28, 40);
            let div_x = left_w;
            let right_x = left_w + 2;
            let right_w = max_x.saturating_sub(right_x + 1).max(20);

            for row in list_top..max_y.saturating_sub(1) {
                put(&mut out, row, div_x, "│", FG_ACCENT);
            }

            if self.filtered_indices.is_empty() {
                put(&mut out, list_top + 1, 2, "Sin resultados.", FG_ACCENT);
            } else {
                let item_w = left_w.saturating_sub(4).max(10);
                for i in 0..list_height {
                    let idx = self.scroll + i;
                    if idx >= shown {
                        break;
                    }
                    let it = &self.all_items[self.filtered_indices[idx]];
                    let row = list_top + i;
                    let is_sel = idx == self.selected;
                    let marker = if is_sel {
                        "▸"
                    } else if it.kind == "cmd" || it.kind == "prompt" {
                        "▶"
                    } else {
                        "·"
                    };
                    let lbl = pad_plain(&it.keys, item_w);
                    if is_sel {
                        let line = pad_plain(&format!(" {} {} ", marker, lbl), left_w);
                        put(&mut out, row, 0, &line, &format!("{}{}", REVERSE, BOLD));
                    } else {
                        let m_st = if it.kind == "cmd" || it.kind == "prompt" {
                            FG_RUN
                        } else {
                            FG_ACCENT
                        };
                        put(&mut out, row, 1, marker, m_st);
                        put(&mut out, row, 3, &lbl, FG_PRIMARY);
                    }
                }
            }

            if let Some(cur) = self.current_item().cloned() {
                let mut y = list_top;
                let lang_badge = if cur.keys.starts_with("Py:") {
                    " Python ".to_string()
                } else if cur.keys.starts_with("C:") {
                    " C ".to_string()
                } else {
                    format!(" {} ", short_cat(&cur.category))
                };
                let hint = "[c: copiar]";
                put(&mut out, y, right_x, &lang_badge, &format!("{}{}", REVERSE, BOLD));
                let title_x = right_x + vis_width(&lang_badge) + 1;
                let title_avail = right_w
                    .saturating_sub(vis_width(&lang_badge) + vis_width(hint) + 2)
                    .max(6);
                let t_disp = truncate_plain(&cur.title, title_avail);
                put(&mut out, y, title_x, &t_disp, FG_KEY);
                if vis_width(&lang_badge) + vis_width(&t_disp) + vis_width(hint) + 3 <= right_w {
                    put(
                        &mut out,
                        y,
                        right_x + right_w - vis_width(hint),
                        hint,
                        FG_ACCENT,
                    );
                }
                y += 1;

                if y < max_y - 1 {
                    for dl in wrap_text(&cur.desc, right_w, 2) {
                        if y >= max_y - 1 {
                            break;
                        }
                        put(&mut out, y, right_x, &dl, FG_PRIMARY);
                        y += 1;
                    }
                }
                if !cur.note.is_empty() && y < max_y - 1 {
                    for nl in wrap_text(&format!("Nota: {}", cur.note), right_w, 1) {
                        if y >= max_y - 1 {
                            break;
                        }
                        put(&mut out, y, right_x, &nl, FG_ACCENT);
                        y += 1;
                    }
                }

                if !cur.example.is_empty() && y + 1 < max_y - 1 {
                    y += 1;
                    let ex_hdr = "─ Ejemplo ";
                    let ex_rule = format!(
                        "{}{}",
                        ex_hdr,
                        "─".repeat(right_w.saturating_sub(vis_width(ex_hdr)))
                    );
                    put(&mut out, y, right_x, &ex_rule, FG_ACCENT);
                    y += 1;
                    let ex_lines: Vec<&str> = cur.example.lines().collect();
                    let gutter_w = ex_lines.len().to_string().len();
                    let out_reserve = if cur.output.is_empty() {
                        0
                    } else {
                        cur.output.lines().count() + 2
                    };
                    let max_ex_rows = (max_y - 1).saturating_sub(y + out_reserve).max(1);
                    for (li, code_line) in ex_lines.iter().take(max_ex_rows).enumerate() {
                        if y >= max_y - 1 {
                            break;
                        }
                        let gutter = format!("{:>width$} │ ", li + 1, width = gutter_w);
                        let gw = vis_width(&gutter);
                        put(&mut out, y, right_x, &gutter, FG_ACCENT);
                        let code_avail = right_w.saturating_sub(gw).max(4);
                        put(
                            &mut out,
                            y,
                            right_x + gw,
                            &truncate_plain(code_line, code_avail),
                            FG_PRIMARY,
                        );
                        y += 1;
                    }
                }

                if !cur.output.is_empty() && y + 1 < max_y - 1 {
                    y += 1;
                    let out_hdr = "─ Salida ";
                    let out_rule = format!(
                        "{}{}",
                        out_hdr,
                        "─".repeat(right_w.saturating_sub(vis_width(out_hdr)))
                    );
                    put(&mut out, y, right_x, &out_rule, FG_ACCENT);
                    y += 1;
                    for ol in cur.output.lines() {
                        if y >= max_y - 1 {
                            break;
                        }
                        put(&mut out, y, right_x, "▸ ", FG_RUN);
                        put(
                            &mut out,
                            y,
                            right_x + 2,
                            &truncate_plain(ol, right_w.saturating_sub(2).max(4)),
                            FG_KEY,
                        );
                        y += 1;
                    }
                }
            }
        } else if self.filtered_indices.is_empty() {
            put(
                &mut out,
                list_top + 1,
                2,
                "Sin resultados. Pulsa Esc para limpiar la búsqueda.",
                FG_ACCENT,
            );
        } else {
            let show_cat_tag = cats[self.cat_index] == ALL_CATEGORY && max_x >= 68;
            let key_col = ((max_x as f64 * 0.28) as usize).clamp(16, 26);
            let tag_col = if show_cat_tag { 14 } else { 0 };
            let title_col = max_x.saturating_sub(key_col + tag_col + 6).max(10);

            for i in 0..list_height {
                let idx = self.scroll + i;
                if idx >= shown {
                    break;
                }
                let it = &self.all_items[self.filtered_indices[idx]];
                let row = list_top + i;
                let is_sel = idx == self.selected;
                let marker = if it.kind == "cmd" || it.kind == "prompt" {
                    "▶"
                } else {
                    "·"
                };
                let keys_s = pad_plain(&it.keys, key_col);
                let title_s = pad_plain(&it.title, title_col);
                let tag_s = if show_cat_tag {
                    format!("[{}]", short_cat(&it.category))
                } else {
                    String::new()
                };

                if is_sel {
                    let mut line = format!(" {} {}  {}", marker, keys_s, title_s);
                    if show_cat_tag {
                        let pad = tag_col.saturating_sub(vis_width(&tag_s) + 1);
                        line.push_str(&format!(" {}{}", " ".repeat(pad), tag_s));
                    }
                    put(
                        &mut out,
                        row,
                        0,
                        &pad_plain(&line, max_x),
                        &format!("{}{}", REVERSE, BOLD),
                    );
                } else {
                    let m_st = if it.kind == "cmd" || it.kind == "prompt" {
                        FG_RUN
                    } else {
                        FG_ACCENT
                    };
                    put(&mut out, row, 1, marker, m_st);
                    put(&mut out, row, 3, &keys_s, FG_KEY);
                    put(&mut out, row, 3 + key_col + 2, &title_s, FG_PRIMARY);
                    if show_cat_tag {
                        put(
                            &mut out,
                            row,
                            max_x.saturating_sub(vis_width(&tag_s) + 2),
                            &tag_s,
                            FG_ACCENT,
                        );
                    }
                }
            }
        }

        // Detail panel
        if !gallery && detail_top < max_y - 1 {
            put(&mut out, detail_top, 0, &"─".repeat(max_x), FG_ACCENT);
            if let Some(cur) = self.current_item().cloned() {
                let avail_h = (max_y - 1).saturating_sub(detail_top + 1);
                let hint = format!(" [{}]", cur.action_hint());
                let head = format!(" {}  —  {}", cur.keys, cur.title);
                put(&mut out, detail_top + 1, 0, &head, FG_KEY);
                if vis_width(&head) + vis_width(&hint) + 2 < max_x {
                    put(
                        &mut out,
                        detail_top + 1,
                        max_x.saturating_sub(vis_width(&hint) + 1),
                        &hint,
                        FG_ACCENT,
                    );
                }
                if avail_h >= 2 {
                    let max_dl = if avail_h >= 4 { 2 } else { 1 };
                    for (li, dl) in wrap_text(&cur.desc, max_x.saturating_sub(3), max_dl)
                        .into_iter()
                        .enumerate()
                    {
                        put(&mut out, detail_top + 2 + li, 1, &dl, FG_PRIMARY);
                    }
                }
                if avail_h >= 3 && !cur.note.is_empty() {
                    put(
                        &mut out,
                        max_y - 2,
                        1,
                        &format!("Nota: {}", cur.note),
                        FG_ACCENT,
                    );
                } else if avail_h >= 4 && cur.custom {
                    put(
                        &mut out,
                        max_y - 2,
                        1,
                        "Personalizado (pulsa d para borrar)",
                        FG_ACCENT,
                    );
                }
            }
        }

        // Bottom bar
        let bar_y = max_y - 1;
        if !self.status_msg.is_empty() {
            let st = if self.status_is_err {
                format!("{}{}", FG_RUN, REVERSE)
            } else {
                format!("{}{}", FG_ACCENT, REVERSE)
            };
            put(
                &mut out,
                bar_y,
                0,
                &pad_plain(&format!(" {} ", self.status_msg), max_x),
                &st,
            );
        } else if self.searching {
            put(
                &mut out,
                bar_y,
                0,
                &pad_plain(
                    " Búsqueda activa · Enter: fijar filtro · Esc: limpiar y salir ",
                    max_x,
                ),
                REVERSE,
            );
        } else {
            put(
                &mut out,
                bar_y,
                0,
                " ↑↓/jk mover · Tab/←→ cat · / buscar · Enter acción · c copiar · a añadir · d borrar · q salir ",
                FG_ACCENT,
            );
        }

        out.push_str("\x1b[?2026l");
        out
    }

    fn prompt_line(&mut self, label: &str, initial: &str) -> Option<String> {
        let mut buf: Vec<char> = initial.chars().collect();
        let mut stdout = io::stdout();
        let _ = write!(stdout, "\x1b[?25h");
        let _ = stdout.flush();

        let res = loop {
            let (max_x, max_y) = get_term_size();
            let bar_y = max_y;
            let shown_label = format!(" {}", label);
            let full: String = buf.iter().collect();
            let room = max_x.saturating_sub(vis_width(&shown_label) + 3).max(4);
            let text = if vis_width(&full) > room {
                let chars: Vec<char> = full.chars().collect();
                let tail: String = chars[chars.len().saturating_sub(room - 1)..]
                    .iter()
                    .collect();
                format!("…{}", tail)
            } else {
                full.clone()
            };
            let _ = write!(
                stdout,
                "\x1b[{};1H{}{}\x1b[{};1H{}{}{}{}{}{}{}\x1b[{};{}H",
                bar_y,
                REVERSE,
                " ".repeat(max_x),
                bar_y,
                REVERSE,
                BOLD,
                shown_label,
                RESET,
                REVERSE,
                text,
                RESET,
                bar_y,
                (vis_width(&shown_label) + vis_width(&text) + 1).min(max_x)
            );
            let _ = stdout.flush();

            let Some(k) = self.input.read_key_blocking() else {
                break None;
            };
            match k.as_str() {
                "ENTER" => break Some(buf.iter().collect::<String>().trim().to_string()),
                "ESC" | "CTRL_C" => break None,
                "BACKSPACE" => {
                    buf.pop();
                }
                s if s.chars().count() == 1 => {
                    let ch = s.chars().next().unwrap();
                    if !ch.is_control() {
                        buf.push(ch);
                    }
                }
                _ => {}
            }
        };

        let _ = write!(stdout, "\x1b[?25l");
        let _ = stdout.flush();
        res
    }

    fn run_shell_background(&mut self, command: &str, label: &str) {
        let mut cmd = Command::new("/bin/zsh");
        cmd.args(["-c", command]).env("PATH", enriched_path());
        match run_command_timeout(&mut cmd, Duration::from_secs(15)) {
            Ok(proc) if proc.status.success() => {
                let out = String::from_utf8_lossy(&proc.stdout);
                let summary = out
                    .trim()
                    .lines()
                    .next()
                    .map(|s| s.to_string())
                    .unwrap_or_else(|| format!("Listo: {}", label));
                self.set_status(format!("✓ {}", summary), false);
            }
            Ok(proc) => {
                let err = String::from_utf8_lossy(&proc.stderr);
                let out = String::from_utf8_lossy(&proc.stdout);
                let summary = err
                    .trim()
                    .lines()
                    .next()
                    .or_else(|| out.trim().lines().next())
                    .map(|s| s.to_string())
                    .unwrap_or_else(|| format!("código {:?}", proc.status.code()));
                self.set_status(format!("Error ({}): {}", label, summary), true);
            }
            Err(e) => self.set_status(format!("Error ({}): {}", label, e), true),
        }
    }

    fn run_shell_foreground(&mut self, command: &str, pause: bool) {
        let mut stdout = io::stdout();
        let _ = write!(stdout, "\x1b[?25h\x1b[?1049l");
        let _ = stdout.flush();
        if let Some(ref old) = self.old_termios {
            restore_term(old);
        }

        println!("\x1b[2m$ {}\x1b[0m\n", command);
        let _ = Command::new("/bin/zsh")
            .args(["-c", command])
            .env("PATH", enriched_path())
            .status();
        if pause {
            print!("\nPulsa Enter para volver a Comandos...");
            let _ = io::stdout().flush();
            let mut line = String::new();
            let _ = io::stdin().read_line(&mut line);
        }

        self.old_termios = set_raw_mode();
        let _ = write!(stdout, "\x1b[?1049h\x1b[?25l");
        let _ = stdout.flush();
    }

    fn execute_item(&mut self, it: Item) {
        if it.kind == "shortcut" {
            let (ok, msg) = copy_to_clipboard(it.text_to_copy());
            self.set_status(msg, !ok);
            return;
        }
        if it.kind == "prompt" {
            let lbl = if it.prompt_label.is_empty() {
                "Valor: "
            } else {
                &it.prompt_label
            };
            let Some(val) = self.prompt_line(lbl, "").filter(|s| !s.is_empty()) else {
                self.set_status("Cancelado.", false);
                return;
            };
            if it.run_cmd == "__MKDIR__" {
                let target = expand_path(&val);
                match fs::create_dir_all(&target) {
                    Ok(()) => self.set_status(format!("✓ Carpeta creada: {}", target.display()), false),
                    Err(e) => self.set_status(format!("Error creando carpeta: {}", e), true),
                }
                return;
            }
            if it.run_cmd == "__TOUCH__" {
                let target = expand_path(&val);
                if let Some(p) = target.parent() {
                    let _ = fs::create_dir_all(p);
                }
                match fs::OpenOptions::new().create(true).append(true).open(&target) {
                    Ok(_) => self.set_status(format!("✓ Archivo creado: {}", target.display()), false),
                    Err(e) => self.set_status(format!("Error creando archivo: {}", e), true),
                }
                return;
            }
            let command = it.run_cmd.replace("{arg}", &shlex_quote(&val));
            if it.background {
                self.run_shell_background(&command, &it.title);
            } else {
                self.run_shell_foreground(&command, it.pause);
            }
            return;
        }
        if it.background {
            self.run_shell_background(&it.run_cmd, &it.title);
        } else {
            self.run_shell_foreground(&it.run_cmd, it.pause);
        }
    }

    fn add_custom_item(&mut self) {
        let Some(keys) = self
            .prompt_line("Comando o atajo (ej. docker ps): ", "")
            .filter(|s| !s.is_empty())
        else {
            self.set_status("Cancelado.", false);
            return;
        };
        let Some(title) = self
            .prompt_line("Descripción corta: ", "")
            .filter(|s| !s.is_empty())
        else {
            self.set_status("Cancelado.", false);
            return;
        };
        let Some(cat_raw) =
            self.prompt_line(&format!("Categoría (Enter = {}): ", CUSTOM_CATEGORY), "")
        else {
            self.set_status("Cancelado.", false);
            return;
        };
        let cat = if cat_raw.trim().is_empty() {
            CUSTOM_CATEGORY.to_string()
        } else {
            cat_raw.trim().to_string()
        };
        let Some(ans) = self.prompt_line("¿Ejecutable en terminal? (s/n, Enter = s): ", "") else {
            self.set_status("Cancelado.", false);
            return;
        };
        let is_cmd = !matches!(ans.to_lowercase().as_str(), "n" | "no");

        let new_idx = self.all_items.len();
        self.all_items.push(Item {
            category: cat,
            keys: keys.clone(),
            title: title.clone(),
            desc: title,
            note: "Añadido por ti (guardado en ~/.config/comandos/custom.json).".into(),
            kind: if is_cmd { "cmd".into() } else { "shortcut".into() },
            run_cmd: if is_cmd { keys.clone() } else { String::new() },
            copy_text: keys.clone(),
            background: false,
            pause: is_cmd,
            prompt_label: String::new(),
            custom: true,
            example: String::new(),
            output: String::new(),
        });
        let (ok, msg) = save_custom_items(&self.all_items);
        self.apply_filter();
        if ok {
            if let Some(pos) = self.filtered_indices.iter().position(|&i| i == new_idx) {
                self.selected = pos;
            }
            self.set_status(format!("✓ Añadido: {}", keys), false);
        } else {
            self.set_status(msg, true);
        }
    }

    fn delete_custom_item(&mut self) {
        let Some(&orig_idx) = self.filtered_indices.get(self.selected) else {
            return;
        };
        let cur = self.all_items[orig_idx].clone();
        if !cur.custom {
            self.set_status(
                "Solo puedes borrar comandos personalizados (añadidos con 'a').",
                true,
            );
            return;
        }
        let Some(ans) = self.prompt_line(&format!("¿Borrar '{}'? (s/n): ", cur.keys), "") else {
            self.set_status("Cancelado.", false);
            return;
        };
        if !matches!(ans.to_lowercase().as_str(), "s" | "si" | "sí" | "y" | "yes") {
            self.set_status("Cancelado.", false);
            return;
        }
        self.all_items.remove(orig_idx);
        let (ok, msg) = save_custom_items(&self.all_items);
        self.apply_filter();
        self.set_status(
            if ok {
                format!("✓ Eliminado: {}", cur.keys)
            } else {
                msg
            },
            !ok,
        );
    }

    fn run(&mut self) {
        self.old_termios = set_raw_mode();
        let resized = Arc::new(AtomicBool::new(false));
        let _ = signal_hook::flag::register(signal_hook::consts::SIGWINCH, Arc::clone(&resized));

        let mut stdout = io::stdout();
        let _ = write!(stdout, "\x1b[?1049h\x1b[?25l");
        let _ = stdout.flush();

        let mut dirty = true;
        loop {
            if resized.swap(false, Ordering::Relaxed) {
                dirty = true;
            }
            if dirty {
                let (max_x, max_y) = get_term_size();
                let frame = self.render_to_str(max_x, max_y);
                let _ = stdout.write_all(frame.as_bytes());
                let _ = stdout.flush();
                dirty = false;
            }

            let k = match self.input.poll_key(120) {
                KeyPoll::Key(k) => k,
                KeyPoll::Timeout => continue,
                KeyPoll::Eof => break,
            };
            if k.is_empty() {
                continue;
            }
            dirty = true;
            let (max_x, max_y) = get_term_size();

            self.status_msg.clear();
            self.status_is_err = false;

            if self.searching {
                match k.as_str() {
                    "ESC" => {
                        self.searching = false;
                        self.query.clear();
                        self.apply_filter();
                    }
                    "ENTER" => {
                        self.searching = false;
                    }
                    "BACKSPACE" => {
                        self.query.pop();
                        self.selected = 0;
                        self.apply_filter();
                    }
                    "DOWN" => {
                        self.selected =
                            (self.selected + 1).min(self.filtered_indices.len().saturating_sub(1));
                    }
                    "UP" => {
                        self.selected = self.selected.saturating_sub(1);
                    }
                    "CTRL_C" => break,
                    s if s.chars().count() == 1 => {
                        self.query.push_str(s);
                        self.selected = 0;
                        self.apply_filter();
                    }
                    _ => {}
                }
                continue;
            }

            let cats_len = self.categories().len();
            let (_, list_height, _) = self.list_bounds(max_y, self.is_gallery_mode(max_x));

            match k.as_str() {
                "q" | "Q" | "ESC" | "CTRL_C" => break,
                "/" => self.searching = true,
                "j" | "DOWN" => {
                    if !self.filtered_indices.is_empty() {
                        self.selected = (self.selected + 1).min(self.filtered_indices.len() - 1);
                    }
                }
                "k" | "UP" => self.selected = self.selected.saturating_sub(1),
                "g" | "HOME" => self.selected = 0,
                "G" | "END" => self.selected = self.filtered_indices.len().saturating_sub(1),
                "NPAGE" => {
                    self.selected = (self.selected + list_height)
                        .min(self.filtered_indices.len().saturating_sub(1));
                }
                "PPAGE" => self.selected = self.selected.saturating_sub(list_height),
                "TAB" | "l" | "RIGHT" => {
                    self.cat_index = (self.cat_index + 1) % cats_len;
                    self.selected = 0;
                    self.apply_filter();
                }
                "h" | "LEFT" | "BTAB" => {
                    self.cat_index = (self.cat_index + cats_len - 1) % cats_len;
                    self.selected = 0;
                    self.apply_filter();
                }
                "c" | "y" => {
                    if let Some(cur) = self.current_item().cloned() {
                        let (ok, msg) = copy_to_clipboard(cur.text_to_copy());
                        self.set_status(msg, !ok);
                    }
                }
                "ENTER" => {
                    if let Some(cur) = self.current_item().cloned() {
                        self.execute_item(cur);
                    }
                }
                "a" => self.add_custom_item(),
                "d" => self.delete_custom_item(),
                s if s.len() == 1 && s.as_bytes()[0].is_ascii_digit() => {
                    let idx = (s.as_bytes()[0] - b'0') as usize;
                    if idx < cats_len {
                        self.cat_index = idx;
                        self.selected = 0;
                        self.apply_filter();
                    }
                }
                _ => {}
            }
        }

        let _ = write!(stdout, "\x1b[?25h\x1b[?1049l");
        let _ = stdout.flush();
        if let Some(ref old) = self.old_termios {
            restore_term(old);
        }
    }
}

fn print_list(query: &str) {
    let mut items = build_catalog();
    let q_norm = normalize(query.trim());
    let tokens: Vec<&str> = q_norm.split_whitespace().collect();
    if !tokens.is_empty() {
        items.retain(|it| {
            let hay = normalize(&format!(
                "{} {} {} {} {} {}",
                it.keys, it.title, it.desc, it.note, it.category, it.run_cmd
            ));
            tokens.iter().all(|tok| hay.contains(tok))
        });
    }
    if items.is_empty() {
        println!("No se encontraron comandos para: {:?}", query);
        return;
    }

    let mut order: Vec<String> = Vec::new();
    let mut grouped: BTreeMap<String, Vec<Item>> = BTreeMap::new();
    for it in items {
        if !order.contains(&it.category) {
            order.push(it.category.clone());
        }
        grouped.entry(it.category.clone()).or_default().push(it);
    }

    for cat in order {
        if let Some(entries) = grouped.get(&cat) {
            println!("\n── {} ──", cat);
            for it in entries {
                let marker = if it.kind == "cmd" || it.kind == "prompt" {
                    "▶"
                } else {
                    "·"
                };
                println!("  {} {:<28} {}", marker, it.keys, it.title);
                if !it.note.is_empty() {
                    println!("      Nota: {}", it.note);
                }
            }
        }
    }
    println!();
}

fn print_help() {
    println!(
        r#"Uso: comandos [opciones] [búsqueda]

Panel interactivo de comandos y atajos diarios adaptado a tu Mac
(AeroSpace, Kitty, Zsh, Sequoia scripts, Neovim/Kandly y teclado Latin American).

Opciones:
  -l, --list [búsqueda]  Imprime la lista por categoría y sale
  -h, --help             Muestra esta ayuda

Atajos dentro del programa:
  ↑/↓ o j/k              Mover selección
  Tab / ←/→ / 0..8       Cambiar categoría
  /                      Buscar en vivo (ignora acentos)
  Enter                  Ejecutar comando o copiar atajo
  c                      Copiar al portapapeles (pbcopy)
  a                      Añadir comando personalizado
  d                      Borrar comando personalizado
  q / Esc                Salir"#
    );
}

fn main() {
    env::set_var("PATH", enriched_path());
    if env::var_os("LANG").is_none() && env::var_os("LC_ALL").is_none() {
        env::set_var("LANG", "es_MX.UTF-8");
    }

    let args: Vec<String> = env::args().collect();
    if let Some(first) = args.get(1) {
        if first == "-h" || first == "--help" {
            print_help();
            return;
        }
        if first == "-l" || first == "--list" {
            let q = args[2..].join(" ");
            print_list(&q);
            return;
        }
        if first == "--render-test" {
            let (w, h) = args
                .get(2)
                .and_then(|s| s.split_once('x'))
                .and_then(|(w, h)| Some((w.parse().ok()?, h.parse().ok()?)))
                .unwrap_or((104, 34));
            let mut app = App::new(args.get(3).cloned().unwrap_or_default());
            println!("{}", app.render_to_str(w, h));
            return;
        }
    }

    let initial_query = if args.len() >= 2 {
        args[1..].join(" ")
    } else {
        String::new()
    };

    let is_tty = unsafe { libc::isatty(libc::STDIN_FILENO) != 0 && libc::isatty(libc::STDOUT_FILENO) != 0 };
    if !is_tty {
        print_list(&initial_query);
        return;
    }

    let mut app = App::new(initial_query);
    app.run();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_accent_insensitive_search() {
        assert_eq!(normalize("Búsqueda Rápida ÁÉÍÓÚ"), "busqueda rapida aeiou");
        let mut app = App::new("busqueda".to_string());
        assert!(!app.filtered_indices.is_empty());
        app.query = "carpetas".to_string();
        app.apply_filter();
        assert!(!app.filtered_indices.is_empty());
    }

    #[test]
    fn test_render_gallery_and_normal() {
        let mut app = App::new(String::new());
        let f1 = app.render_to_str(104, 34);
        assert!(f1.contains("Comandos & Atajos"));
        // Switch to Python & C tab
        app.cat_index = 8;
        app.apply_filter();
        let f2 = app.render_to_str(104, 34);
        assert!(f2.contains("Ejemplo"));
        assert!(f2.contains("Salida"));
    }

    #[test]
    fn test_parse_keys_burst_utf8_and_arrows() {
        let keys = parse_keys("git status\x1b[A\x1b[Bá\r".as_bytes());
        assert_eq!(
            keys,
            vec!["g", "i", "t", " ", "s", "t", "a", "t", "u", "s", "UP", "DOWN", "á", "ENTER"]
        );
    }
}
