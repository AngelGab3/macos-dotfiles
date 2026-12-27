use crate::c_engine::{build_c_flowchart, run_c_code, VisualOutput};
use crate::markdown::{render_equation_png, render_latex_str, render_markdown_str};
use crate::py_bridge::PyWorkerManager;
use crate::tex_engine::{
    compile_latex_pdf, get_pdf_page_count, is_pdf_stale, render_pdf_page, sibling_pdf,
    synctex_page_for_line, TexCompileResult,
};
use crate::theme::{
    bg, display_width, fg, highlight_word_occurrence_in_ansi, in_kitty, kitty_clear_seq,
    kitty_place_seq, pad_vis, pad_vis_align, truncate_vis, KittyBox, ACCENT_AHEAD, ACCENT_CLEAN,
    ACCENT_ERR, BG_HEADER, BOLD, BORDER_SUBTLE, FG_MUTED, FG_PRIMARY, FG_SECONDARY, RESET,
};
use serde_json::Value;
use std::fs;
use std::io::{self, BufRead, BufReader, Write};
use std::os::unix::io::RawFd;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::Arc;
use std::thread;
use std::time::Instant;

enum LiveEvent {
    Cmd(Value),
    EqReady(u64, Vec<(String, PathBuf)>),
    JobDone(u64, String, String, VisualOutput),
    PyProgress(u64, Vec<(String, PathBuf)>),
    PdfPageReady(u64, PathBuf, usize, usize, PathBuf),
    TexCompileDone(u64, PathBuf, TexCompileResult, usize),
    WorkerExit,
}

fn wake_pipe(fd: RawFd) {
    if fd >= 0 {
        let b = [1u8];
        unsafe {
            libc::write(fd, b.as_ptr() as *const libc::c_void, 1);
        }
    }
}

fn get_term_size_px() -> (usize, usize, f64, f64) {
    let mut ws: libc::winsize = unsafe { std::mem::zeroed() };
    let rc = unsafe { libc::ioctl(libc::STDOUT_FILENO, libc::TIOCGWINSZ, &mut ws) };
    if rc == 0 && ws.ws_col > 0 && ws.ws_row > 0 {
        let cols = ws.ws_col as usize;
        let rows = ws.ws_row as usize;
        let cw = if ws.ws_xpixel > 0 {
            ws.ws_xpixel as f64 / cols as f64
        } else {
            9.0
        };
        let ch = if ws.ws_ypixel > 0 {
            ws.ws_ypixel as f64 / rows as f64
        } else {
            19.0
        };
        (cols, rows, cw, ch)
    } else {
        (80, 30, 9.0, 19.0)
    }
}

fn set_raw_mode(fd: RawFd) -> Option<libc::termios> {
    let mut old: libc::termios = unsafe { std::mem::zeroed() };
    if unsafe { libc::tcgetattr(fd, &mut old) } != 0 {
        return None;
    }
    let mut raw = old;
    raw.c_lflag &= !(libc::ICANON | libc::ECHO | libc::ISIG | libc::IEXTEN);
    raw.c_iflag &= !(libc::IXON | libc::ICRNL);
    raw.c_cc[libc::VMIN] = 1;
    raw.c_cc[libc::VTIME] = 0;
    unsafe {
        libc::tcsetattr(fd, libc::TCSANOW, &raw);
    }
    Some(old)
}

pub fn send_json_to_socket(sock_path: &Path, json_line: &str) -> io::Result<()> {
    let mut stream = UnixStream::connect(sock_path)?;
    writeln!(stream, "{}", json_line.trim())?;
    stream.flush()
}

pub struct LiveApp {
    sock_path: PathBuf,
    mode_label: String,
    filename: String,
    subtitle: String,
    lines: Vec<String>,
    line_map: Vec<usize>,
    cursor_line: usize,
    cursor_word: String,
    cursor_occ: usize,
    tex_path: Option<PathBuf>,
    pdf_path: Option<PathBuf>,
    pdf_page: usize,
    pdf_pages: usize,
    tex_compiling: bool,
    images: Vec<(String, PathBuf)>,
    img_idx: usize,
    scroll: usize,
    elapsed_ms: u64,
    ok: bool,
    busy: bool,
    gen: u64,
    last_w: usize,
    last_rows: usize,
    kitty_has_img: bool,
    running: bool,
    dirty: bool,
    wake_r: RawFd,
    wake_w: RawFd,
    tx: Sender<LiveEvent>,
    rx: Receiver<LiveEvent>,
    py_tx: Sender<PyJob>,
}

enum PyJob {
    Exec {
        gen: u64,
        code: String,
        filename: String,
        cwd: Option<PathBuf>,
        width: usize,
    },
    Reset,
    Quit,
}

impl LiveApp {
    pub fn new(sock_path: PathBuf) -> io::Result<Self> {
        let mut fds = [0 as RawFd; 2];
        let (wake_r, wake_w) = if unsafe { libc::pipe(fds.as_mut_ptr()) } == 0 {
            unsafe {
                libc::fcntl(fds[0], libc::F_SETFL, libc::O_NONBLOCK);
                libc::fcntl(fds[1], libc::F_SETFL, libc::O_NONBLOCK);
            }
            (fds[0], fds[1])
        } else {
            (-1, -1)
        };

        let (tx, rx) = mpsc::channel();
        let (py_tx, py_rx) = mpsc::channel::<PyJob>();

        // Dedicated background thread owning the persistent Python worker
        let tx_py = tx.clone();
        thread::spawn(move || {
            let mut mgr = PyWorkerManager::new();
            while let Ok(job) = py_rx.recv() {
                match job {
                    PyJob::Exec {
                        gen,
                        code,
                        filename,
                        cwd,
                        width,
                    } => {
                        let tx_prog = tx_py.clone();
                        let out = mgr.exec_code(&code, &filename, cwd.as_deref(), width, move |imgs| {
                            let _ = tx_prog.send(LiveEvent::PyProgress(gen, imgs));
                            wake_pipe(wake_w);
                        });
                        let label = format!("Python · {}", out.subtitle);
                        let _ = tx_py.send(LiveEvent::JobDone(gen, label, filename, out));
                        wake_pipe(wake_w);
                    }
                    PyJob::Reset => {
                        mgr.reset();
                    }
                    PyJob::Quit => {
                        mgr.stop();
                        break;
                    }
                }
            }
            let _ = tx_py.send(LiveEvent::WorkerExit);
        });

        // Unix socket listener thread
        let _ = fs::remove_file(&sock_path);
        if let Some(parent) = sock_path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        let listener = UnixListener::bind(&sock_path)?;
        let tx_sock = tx.clone();
        thread::spawn(move || {
            for conn in listener.incoming() {
                let Ok(stream) = conn else { continue };
                let tx_c = tx_sock.clone();
                thread::spawn(move || {
                    let reader = BufReader::new(stream);
                    for line in reader.lines().map_while(Result::ok) {
                        let trimmed = line.trim();
                        if trimmed.is_empty() {
                            continue;
                        }
                        if let Ok(val) = serde_json::from_str::<Value>(trimmed) {
                            let _ = tx_c.send(LiveEvent::Cmd(val));
                            wake_pipe(wake_w);
                        }
                    }
                });
            }
        });

        let (cols, rows, _, _) = get_term_size_px();
        Ok(Self {
            sock_path,
            mode_label: "Sequoia Live".into(),
            filename: String::new(),
            subtitle: "esperando buffer…".into(),
            lines: vec![
                String::new(),
                format!("  {}{}Sequoia Live listo{}", BOLD, fg(ACCENT_AHEAD), RESET),
                String::new(),
                format!("  {}• Markdown / LaTeX: render en vivo al escribir{}", fg(FG_SECONDARY), RESET),
                format!("  {}• Python: <leader>mr (archivo) · <leader>mc (celda){}", fg(FG_SECONDARY), RESET),
                format!("  {}• C: <leader>mr (clang + splot.h) · <leader>mf (flowchart){}", fg(FG_SECONDARY), RESET),
                String::new(),
                format!("  {}Ecuaciones $$...$$ y gráficas Matplotlib/Seaborn{}", fg(FG_MUTED), RESET),
                format!("  {}se muestran en alta resolución vía Kitty Graphics.{}", fg(FG_MUTED), RESET),
            ],
            line_map: Vec::new(),
            cursor_line: 0,
            cursor_word: String::new(),
            cursor_occ: 0,
            tex_path: None,
            pdf_path: None,
            pdf_page: 1,
            pdf_pages: 0,
            tex_compiling: false,
            images: Vec::new(),
            img_idx: 0,
            scroll: 0,
            elapsed_ms: 0,
            ok: true,
            busy: false,
            gen: 0,
            last_w: cols.saturating_sub(2).max(24),
            last_rows: rows.saturating_sub(3).max(8),
            kitty_has_img: false,
            running: true,
            dirty: true,
            wake_r,
            wake_w,
            tx,
            rx,
            py_tx,
        })
    }

    fn sync_scroll_to_cursor(&mut self) {
        if self.cursor_line == 0 || self.line_map.is_empty() {
            return;
        }
        let mut target_idx: Option<usize> = None;
        if !self.cursor_word.is_empty() {
            let mut seen = 0usize;
            for (idx, &ln) in self.line_map.iter().enumerate() {
                if ln == self.cursor_line {
                    if let Some(raw_ln) = self.lines.get(idx) {
                        let (_, cnt) =
                            highlight_word_occurrence_in_ansi(raw_ln, &self.cursor_word, None, 0);
                        if seen <= self.cursor_occ && self.cursor_occ < seen + cnt {
                            target_idx = Some(idx);
                            break;
                        }
                        seen += cnt;
                    }
                }
            }
        }
        let target_idx = target_idx
            .or_else(|| self.line_map.iter().position(|&ln| ln == self.cursor_line))
            .or_else(|| {
                self.line_map
                    .iter()
                    .rposition(|&ln| ln > 0 && ln <= self.cursor_line)
            });
        let Some(idx) = target_idx else {
            return;
        };
        let vis_h = self.last_rows.max(4);
        if idx < self.scroll || idx >= self.scroll + vis_h {
            self.scroll = idx.saturating_sub(vis_h / 3);
        }
    }

    fn count_word_occurrences_before(&self, up_to_idx: usize) -> usize {
        if self.cursor_line == 0 || self.cursor_word.is_empty() {
            return 0;
        }
        let mut seen = 0usize;
        let limit = up_to_idx.min(self.lines.len());
        for idx in 0..limit {
            if self.line_map.get(idx).copied().unwrap_or(0) == self.cursor_line {
                let (_, cnt) = highlight_word_occurrence_in_ansi(
                    &self.lines[idx],
                    &self.cursor_word,
                    Some(usize::MAX),
                    0,
                );
                seen += cnt;
            }
        }
        seen
    }

    fn format_rendered_row(&self, idx: usize, cols: usize, seen_occ: &mut usize) -> String {
        let Some(raw_ln) = self.lines.get(idx) else {
            return "\x1b[K\r\n".to_string();
        };
        let is_active = self.cursor_line > 0
            && self.line_map.get(idx).copied().unwrap_or(0) == self.cursor_line;
        let gutter = if is_active {
            format!("{}▎{}", fg(ACCENT_AHEAD), RESET)
        } else {
            " ".to_string()
        };
        let styled = if is_active && !self.cursor_word.is_empty() {
            let (hl, cnt) = highlight_word_occurrence_in_ansi(
                raw_ln,
                &self.cursor_word,
                Some(self.cursor_occ),
                *seen_occ,
            );
            *seen_occ += cnt;
            hl
        } else {
            raw_ln.clone()
        };
        format!("{}{} \x1b[K\r\n", gutter, pad_vis(&styled, cols.saturating_sub(2)))
    }

    fn spawn_render_pdf_page(&self, gen: u64, pdf_path: PathBuf, page: usize) {
        let tx = self.tx.clone();
        let wake_w = self.wake_w;
        thread::spawn(move || {
            let pages = get_pdf_page_count(&pdf_path).max(1);
            let pg = page.clamp(1, pages);
            if let Some(png) = render_pdf_page(&pdf_path, pg) {
                let _ = tx.send(LiveEvent::PdfPageReady(gen, pdf_path, pg, pages, png));
                wake_pipe(wake_w);
            }
        });
    }

    fn handle_cmd(&mut self, val: Value) {
        let action = val.get("action").and_then(|v| v.as_str()).unwrap_or("");
        let content = val.get("content").and_then(|v| v.as_str()).unwrap_or("").to_string();
        let filename = val
            .get("filename")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let cwd = val
            .get("cwd")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .map(PathBuf::from);
        let w = self.last_w.max(24);

        match action {
            "md" | "tex" => {
                let t0 = Instant::now();
                self.gen += 1;
                let my_gen = self.gen;
                self.tex_path = None;
                self.pdf_path = None;
                self.pdf_pages = 0;
                self.tex_compiling = false;
                let (mapped, eqs) = if action == "md" {
                    self.mode_label = "MD · Live".into();
                    render_markdown_str(&content, w)
                } else {
                    self.mode_label = "LaTeX · Live".into();
                    render_latex_str(&content, w)
                };
                self.line_map = mapped.iter().map(|(ln, _)| *ln).collect();
                self.lines = mapped.into_iter().map(|(_, s)| s).collect();
                if let Some(cl) = val.get("cursor_line").and_then(|v| v.as_u64()) {
                    self.cursor_line = cl as usize;
                }
                if let Some(cw) = val.get("cursor_word").and_then(|v| v.as_str()) {
                    self.cursor_word = cw.to_string();
                }
                if let Some(co) = val.get("cursor_occ").and_then(|v| v.as_u64()) {
                    self.cursor_occ = co as usize;
                }
                self.sync_scroll_to_cursor();
                self.filename = filename;
                self.ok = true;
                self.busy = false;
                self.elapsed_ms = t0.elapsed().as_millis() as u64;
                self.subtitle = if eqs.is_empty() {
                    "en vivo".into()
                } else {
                    format!("{} ec.", eqs.len())
                };
                if eqs.is_empty() {
                    self.images.clear();
                    self.img_idx = 0;
                } else if in_kitty() {
                    let tx = self.tx.clone();
                    let wake_w = self.wake_w;
                    let eq_list = eqs.into_iter().take(8).collect::<Vec<_>>();
                    thread::spawn(move || {
                        let mut rendered = Vec::new();
                        for (title, expr) in eq_list {
                            if let Some(p) = render_equation_png(&expr) {
                                rendered.push((title, p));
                            }
                        }
                        let _ = tx.send(LiveEvent::EqReady(my_gen, rendered));
                        wake_pipe(wake_w);
                    });
                }
                self.dirty = true;
            }
            "cursor" => {
                self.cursor_line = val.get("line").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
                self.cursor_word = val
                    .get("word")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                self.cursor_occ = val.get("occ").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
                self.sync_scroll_to_cursor();
                self.dirty = true;
            }
            "tex_view" => {
                let filepath = val
                    .get("filepath")
                    .and_then(|v| v.as_str())
                    .unwrap_or("");
                if filepath.is_empty() {
                    return;
                }
                let tex_path = PathBuf::from(filepath);
                let force_compile = val.get("compile").and_then(|v| v.as_bool()).unwrap_or(false);
                let cursor_line = val
                    .get("cursor_line")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(0) as usize;
                let same_tex = self.tex_path.as_deref() == Some(tex_path.as_path());
                if !same_tex {
                    self.pdf_page = 1;
                    self.pdf_pages = 0;
                    self.pdf_path = None;
                    self.images.clear();
                }
                self.gen += 1;
                let my_gen = self.gen;
                self.mode_label = "LaTeX · PDF".into();
                self.filename = filename;
                self.tex_path = Some(tex_path.clone());
                self.line_map.clear();
                self.cursor_word.clear();
                self.cursor_occ = 0;

                let sp = sibling_pdf(&tex_path);
                let has_pdf = sp.is_file();
                if has_pdf {
                    self.pdf_path = Some(sp.clone());
                    self.lines.clear();
                    let tx = self.tx.clone();
                    let wake_w = self.wake_w;
                    let tex_for_sync = tex_path.clone();
                    let fallback_pg = self.pdf_page.max(1);
                    thread::spawn(move || {
                        let pages = get_pdf_page_count(&sp).max(1);
                        let pg = if cursor_line > 0 {
                            synctex_page_for_line(&tex_for_sync, &sp, cursor_line)
                                .unwrap_or(fallback_pg)
                        } else {
                            fallback_pg
                        }
                        .clamp(1, pages);
                        if let Some(png) = render_pdf_page(&sp, pg) {
                            let _ = tx.send(LiveEvent::PdfPageReady(my_gen, sp, pg, pages, png));
                            wake_pipe(wake_w);
                        }
                    });
                } else {
                    self.lines = vec![
                        String::new(),
                        format!("  {}⟳ Compilando PDF con latexmk…{}", fg(ACCENT_AHEAD), RESET),
                    ];
                }

                let need_compile = force_compile || !has_pdf || is_pdf_stale(&tex_path);
                if need_compile && !self.tex_compiling {
                    self.tex_compiling = true;
                    self.busy = true;
                    self.subtitle = "compilando…".into();
                    let tx = self.tx.clone();
                    let wake_w = self.wake_w;
                    thread::spawn(move || {
                        let res = compile_latex_pdf(&tex_path);
                        let _ = tx.send(LiveEvent::TexCompileDone(
                            my_gen,
                            tex_path,
                            res,
                            cursor_line,
                        ));
                        wake_pipe(wake_w);
                    });
                } else if has_pdf && !self.tex_compiling {
                    self.ok = true;
                    self.busy = false;
                }
                self.dirty = true;
            }
            "tex_sync" => {
                if self.tex_compiling {
                    return;
                }
                let line = val.get("line").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
                let (Some(tex_path), Some(pdf_path)) = (self.tex_path.clone(), self.pdf_path.clone())
                else {
                    return;
                };
                if line == 0 || !pdf_path.is_file() {
                    return;
                }
                let cur_pg = self.pdf_page;
                let my_gen = self.gen;
                let tx = self.tx.clone();
                let wake_w = self.wake_w;
                thread::spawn(move || {
                    if let Some(pg) = synctex_page_for_line(&tex_path, &pdf_path, line) {
                        if pg != cur_pg {
                            let pages = get_pdf_page_count(&pdf_path).max(1);
                            let pg = pg.clamp(1, pages);
                            if let Some(png) = render_pdf_page(&pdf_path, pg) {
                                let _ = tx.send(LiveEvent::PdfPageReady(
                                    my_gen, pdf_path, pg, pages, png,
                                ));
                                wake_pipe(wake_w);
                            }
                        }
                    }
                });
            }
            "py_run" => {
                self.gen += 1;
                self.tex_path = None;
                self.pdf_path = None;
                self.pdf_pages = 0;
                self.tex_compiling = false;
                self.line_map.clear();
                self.cursor_line = 0;
                self.cursor_word.clear();
                self.cursor_occ = 0;
                self.mode_label = "Python · …".into();
                self.filename = filename.clone();
                self.subtitle = "ejecutando".into();
                self.busy = true;
                self.dirty = true;
                let _ = self.py_tx.send(PyJob::Exec {
                    gen: self.gen,
                    code: content,
                    filename,
                    cwd,
                    width: w,
                });
            }
            "c_run" => {
                self.gen += 1;
                let my_gen = self.gen;
                self.tex_path = None;
                self.pdf_path = None;
                self.pdf_pages = 0;
                self.tex_compiling = false;
                self.line_map.clear();
                self.cursor_line = 0;
                self.cursor_word.clear();
                self.cursor_occ = 0;
                self.mode_label = "C · clang".into();
                self.filename = filename.clone();
                self.subtitle = "compilando".into();
                self.busy = true;
                self.dirty = true;
                let tx = self.tx.clone();
                let wake_w = self.wake_w;
                thread::spawn(move || {
                    let out = run_c_code(&content, cwd.as_deref(), w);
                    let _ = tx.send(LiveEvent::JobDone(my_gen, "C · clang".into(), filename, out));
                    wake_pipe(wake_w);
                });
            }
            "c_cfg" => {
                let t0 = Instant::now();
                self.gen += 1;
                self.tex_path = None;
                self.pdf_path = None;
                self.pdf_pages = 0;
                self.tex_compiling = false;
                self.line_map.clear();
                self.cursor_line = 0;
                self.cursor_word.clear();
                self.cursor_occ = 0;
                self.mode_label = "C · Flowchart".into();
                self.filename = filename;
                self.lines = build_c_flowchart(&content, w);
                self.images.clear();
                self.img_idx = 0;
                self.ok = true;
                self.busy = false;
                self.subtitle = "CFG en vivo".into();
                self.elapsed_ms = t0.elapsed().as_millis() as u64;
                self.dirty = true;
            }
            "scroll" => {
                let delta = val.get("delta").and_then(|v| v.as_i64()).unwrap_or(0);
                if delta < 0 {
                    self.scroll = self.scroll.saturating_sub((-delta) as usize);
                } else {
                    self.scroll = self.scroll.saturating_add(delta as usize);
                }
                self.dirty = true;
            }
            "img_nav" => {
                let delta = val.get("delta").and_then(|v| v.as_i64()).unwrap_or(0);
                if let Some(pdf_path) = self.pdf_path.clone() {
                    if self.pdf_pages > 1 {
                        let next_pg =
                            (self.pdf_page as i64 + delta).clamp(1, self.pdf_pages as i64) as usize;
                        if next_pg != self.pdf_page {
                            self.pdf_page = next_pg;
                            self.subtitle = format!("Pág {}/{}", next_pg, self.pdf_pages);
                            self.spawn_render_pdf_page(self.gen, pdf_path, next_pg);
                            self.dirty = true;
                        }
                        return;
                    }
                }
                if !self.images.is_empty() {
                    let len = self.images.len() as i64;
                    self.img_idx = ((self.img_idx as i64 + delta).rem_euclid(len)) as usize;
                    self.dirty = true;
                }
            }
            "py_reset" => {
                let _ = self.py_tx.send(PyJob::Reset);
                self.subtitle = "worker reiniciado".into();
                self.dirty = true;
            }
            "clear" => {
                self.lines.clear();
                self.line_map.clear();
                self.cursor_line = 0;
                self.cursor_word.clear();
                self.cursor_occ = 0;
                self.tex_path = None;
                self.pdf_path = None;
                self.pdf_pages = 0;
                self.tex_compiling = false;
                self.images.clear();
                self.img_idx = 0;
                self.scroll = 0;
                self.dirty = true;
            }
            "quit" => {
                self.running = false;
            }
            _ => {}
        }
    }

    fn drain_events(&mut self) {
        while let Ok(ev) = self.rx.try_recv() {
            match ev {
                LiveEvent::Cmd(val) => self.handle_cmd(val),
                LiveEvent::EqReady(g, imgs) => {
                    if g == self.gen {
                        self.images = imgs;
                        self.img_idx = self.img_idx.min(self.images.len().saturating_sub(1));
                        self.dirty = true;
                    }
                }
                LiveEvent::PyProgress(g, imgs) => {
                    if g == self.gen && !imgs.is_empty() {
                        self.images = imgs;
                        self.img_idx = 0;
                        self.dirty = true;
                    }
                }
                LiveEvent::JobDone(g, label, fname, out) => {
                    if g == self.gen {
                        self.mode_label = label;
                        self.filename = fname;
                        self.subtitle = out.subtitle;
                        self.lines = out.lines;
                        self.images = out.images;
                        self.img_idx = 0;
                        self.scroll = 0;
                        self.elapsed_ms = out.elapsed_ms;
                        self.ok = out.ok;
                        self.busy = false;
                        self.dirty = true;
                    }
                }
                LiveEvent::PdfPageReady(g, pdf, pg, pages, png) => {
                    if g == self.gen {
                        self.pdf_path = Some(pdf);
                        self.pdf_page = pg;
                        self.pdf_pages = pages;
                        self.lines.clear();
                        self.images = vec![(
                            format!("{} · Pág {}/{}", self.filename, pg, pages),
                            png,
                        )];
                        self.img_idx = 0;
                        self.ok = true;
                        if !self.tex_compiling {
                            self.subtitle = format!("Pág {}/{}", pg, pages);
                        }
                        self.dirty = true;
                    }
                }
                LiveEvent::TexCompileDone(g, tex_path, res, desired_line) => {
                    self.tex_compiling = false;
                    self.busy = false;
                    self.elapsed_ms = res.elapsed_ms;
                    if g == self.gen || self.tex_path.as_deref() == Some(tex_path.as_path()) {
                        if res.ok {
                            if let Some(pdf) = res.pdf_path {
                                self.ok = true;
                                self.pdf_path = Some(pdf.clone());
                                self.subtitle = "PDF ✓".into();
                                let tx = self.tx.clone();
                                let wake_w = self.wake_w;
                                let my_gen = self.gen;
                                let fallback_pg = self.pdf_page.max(1);
                                thread::spawn(move || {
                                    let pages = get_pdf_page_count(&pdf).max(1);
                                    let pg = if desired_line > 0 {
                                        synctex_page_for_line(&tex_path, &pdf, desired_line)
                                            .unwrap_or(fallback_pg)
                                    } else {
                                        fallback_pg
                                    }
                                    .clamp(1, pages);
                                    if let Some(png) = render_pdf_page(&pdf, pg) {
                                        let _ = tx.send(LiveEvent::PdfPageReady(
                                            my_gen, pdf, pg, pages, png,
                                        ));
                                        wake_pipe(wake_w);
                                    }
                                });
                            }
                        } else {
                            self.ok = false;
                            self.subtitle = "error LaTeX".into();
                            self.images.clear();
                            let mut err_lines = vec![
                                format!(
                                    "{}{}✗ Error al compilar LaTeX ({}ms){}",
                                    BOLD,
                                    fg(ACCENT_ERR),
                                    res.elapsed_ms,
                                    RESET
                                ),
                                String::new(),
                            ];
                            let src = if !res.errors.is_empty() {
                                &res.errors
                            } else {
                                &res.log_tail
                            };
                            for ln in src.iter().take(28) {
                                err_lines.push(format!("{}{}{}", fg(ACCENT_ERR), ln, RESET));
                            }
                            self.lines = err_lines;
                        }
                        self.dirty = true;
                    }
                }
                LiveEvent::WorkerExit => {}
            }
        }
    }

    fn render_frame(&mut self, cols: usize, rows: usize, cell_w: f64, cell_h: f64) -> String {
        let cols = cols.max(24);
        let rows = rows.max(8);
        self.last_w = cols.saturating_sub(2).max(20);
        let body_h = rows.saturating_sub(2).max(4);
        self.last_rows = body_h;

        let mut frame = String::with_capacity(cols * rows * 2);
        frame.push_str("\x1b[H");
        if self.kitty_has_img {
            frame.push_str(kitty_clear_seq());
            self.kitty_has_img = false;
        }

        // Header bar
        let status_col = if self.busy {
            ACCENT_AHEAD
        } else if self.ok {
            ACCENT_CLEAN
        } else {
            ACCENT_ERR
        };
        let spin = if self.busy { "⟳ " } else { "◆ " };
        let fn_part = if self.filename.is_empty() {
            String::new()
        } else {
            format!(" · {}", truncate_vis(&self.filename, 24))
        };
        let left = format!(
            " {}{}{}{}{}{}{}",
            fg(status_col),
            spin,
            BOLD,
            self.mode_label,
            RESET,
            bg(BG_HEADER),
            format!("{}{}", fg(FG_PRIMARY), fn_part)
        );
        let right = format!(
            "{}{} · {}ms ",
            fg(FG_MUTED),
            self.subtitle,
            self.elapsed_ms
        );
        let gap = cols
            .saturating_sub(display_width(&left) + display_width(&right))
            .max(1);
        frame.push_str(&format!(
            "{}{}{}{}{}{}\x1b[K\r\n",
            bg(BG_HEADER),
            left,
            " ".repeat(gap),
            right,
            RESET,
            ""
        ));

        // Body: text + optional Kitty Graphics split
        let active_img = self.images.get(self.img_idx).filter(|(_, p)| p.is_file()).cloned();
        let mut img_cmd = String::new();

        if let Some((ref img_title, ref img_path)) = active_img {
            if in_kitty() && body_h >= 10 {
                let text_ratio_h = if self.lines.is_empty() {
                    0
                } else {
                    (body_h * 42 / 100).min(self.lines.len().saturating_add(1)).max(4)
                };
                let has_sep = text_ratio_h > 0;
                let sep_h = if has_sep { 1 } else { 0 };
                let img_hdr_h = 1;
                let img_h = body_h.saturating_sub(text_ratio_h + sep_h + img_hdr_h).max(4);

                let max_scroll = self.lines.len().saturating_sub(text_ratio_h);
                self.scroll = self.scroll.min(max_scroll);
                let mut seen_occ = self.count_word_occurrences_before(self.scroll);
                for r in 0..text_ratio_h {
                    frame.push_str(&self.format_rendered_row(self.scroll + r, cols, &mut seen_occ));
                }
                if has_sep {
                    frame.push_str(&format!(
                        "{}{}{}\x1b[K\r\n",
                        fg(BORDER_SUBTLE),
                        "─".repeat(cols),
                        RESET
                    ));
                }
                let img_top_row = 2 + text_ratio_h + sep_h;
                let badge = format!(
                    " {} ({}/{})",
                    truncate_vis(img_title, cols.saturating_sub(14).max(8)),
                    self.img_idx + 1,
                    self.images.len()
                );
                frame.push_str(&format!(
                    "{}{}\x1b[K\r\n",
                    pad_vis_align(&format!("{}{}{}", fg(ACCENT_AHEAD), badge, RESET), cols, "center"),
                    ""
                ));
                for _ in 0..img_h {
                    frame.push_str("\x1b[K\r\n");
                }
                img_cmd = kitty_place_seq(
                    img_path,
                    KittyBox {
                        row: img_top_row + 1,
                        col: 2,
                        cols: cols.saturating_sub(2),
                        rows: img_h,
                        cell_w,
                        cell_h,
                    },
                    77,
                );
                self.kitty_has_img = !img_cmd.is_empty();
            } else {
                self.render_text_only(&mut frame, cols, body_h);
            }
        } else {
            self.render_text_only(&mut frame, cols, body_h);
        }

        // Footer bar
        let (scroll_info, hints) = if self.pdf_pages > 0 {
            (
                format!("Pág {}/{}", self.pdf_page, self.pdf_pages),
                "[/]:pág  q:salir",
            )
        } else {
            let fig_info = if self.images.is_empty() {
                String::new()
            } else {
                format!(" · Fig {}/{}", self.img_idx + 1, self.images.len())
            };
            (
                format!("Lín {}/{}{}", self.scroll + 1, self.lines.len().max(1), fig_info),
                "j/k:scroll  [/]:fig  x:reset  q:salir",
            )
        };
        let fgap = cols
            .saturating_sub(scroll_info.len() + hints.len() + 2)
            .max(1);
        frame.push_str(&format!(
            "{} {}{}{}{}{} {}",
            bg(BG_HEADER),
            fg(FG_MUTED),
            scroll_info,
            " ".repeat(fgap),
            fg(FG_SECONDARY),
            hints,
            RESET
        ));

        frame.push_str(&img_cmd);
        frame
    }

    fn render_text_only(&mut self, frame: &mut String, cols: usize, body_h: usize) {
        let max_scroll = self.lines.len().saturating_sub(body_h);
        self.scroll = self.scroll.min(max_scroll);
        let mut seen_occ = self.count_word_occurrences_before(self.scroll);
        for r in 0..body_h {
            frame.push_str(&self.format_rendered_row(self.scroll + r, cols, &mut seen_occ));
        }
    }

    pub fn run(&mut self) {
        let fd = libc::STDIN_FILENO;
        let old_attrs = set_raw_mode(fd);
        let resized = Arc::new(AtomicBool::new(false));
        let _ = signal_hook::flag::register(signal_hook::consts::SIGWINCH, Arc::clone(&resized));

        let mut stdout = io::stdout();
        let _ = write!(stdout, "\x1b[?1049h\x1b[?25l");
        let _ = stdout.flush();

        let mut buf = [0u8; 256];
        let mut wake_buf = [0u8; 128];

        while self.running {
            self.drain_events();
            if resized.swap(false, Ordering::Relaxed) {
                self.dirty = true;
            }
            if self.dirty {
                let (cols, rows, cw, ch) = get_term_size_px();
                let frame = self.render_frame(cols, rows, cw, ch);
                let _ = stdout.write_all(frame.as_bytes());
                let _ = stdout.flush();
                self.dirty = false;
            }

            let mut rfds: libc::fd_set = unsafe { std::mem::zeroed() };
            unsafe {
                libc::FD_ZERO(&mut rfds);
                libc::FD_SET(fd, &mut rfds);
                if self.wake_r >= 0 {
                    libc::FD_SET(self.wake_r, &mut rfds);
                }
            }
            let nfds = fd.max(self.wake_r) + 1;
            let mut tv = libc::timeval {
                tv_sec: 0,
                tv_usec: 100_000,
            };
            let rc = unsafe {
                libc::select(
                    nfds,
                    &mut rfds,
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    &mut tv,
                )
            };
            if rc < 0 {
                if io::Error::last_os_error().raw_os_error() == Some(libc::EINTR) {
                    continue;
                }
                break;
            }
            if self.wake_r >= 0 && unsafe { libc::FD_ISSET(self.wake_r, &rfds) } {
                while unsafe {
                    libc::read(
                        self.wake_r,
                        wake_buf.as_mut_ptr() as *mut libc::c_void,
                        wake_buf.len(),
                    )
                } > 0
                {}
            }
            if unsafe { libc::FD_ISSET(fd, &rfds) } {
                let n = unsafe { libc::read(fd, buf.as_mut_ptr() as *mut libc::c_void, buf.len()) };
                if n > 0 {
                    for &b in &buf[..n as usize] {
                        match b {
                            b'q' | b'Q' => self.running = false,
                            b'j' => {
                                self.scroll = self.scroll.saturating_add(2);
                                self.dirty = true;
                            }
                            b'k' => {
                                self.scroll = self.scroll.saturating_sub(2);
                                self.dirty = true;
                            }
                            b'g' => {
                                self.scroll = 0;
                                self.dirty = true;
                            }
                            b'G' => {
                                self.scroll = usize::MAX / 2;
                                self.dirty = true;
                            }
                            b']' | b'n' => {
                                if let Some(pdf_path) = self.pdf_path.clone() {
                                    if self.pdf_pages > 1 {
                                        let next_pg = (self.pdf_page + 1).min(self.pdf_pages);
                                        if next_pg != self.pdf_page {
                                            self.pdf_page = next_pg;
                                            self.subtitle =
                                                format!("Pág {}/{}", next_pg, self.pdf_pages);
                                            self.spawn_render_pdf_page(
                                                self.gen,
                                                pdf_path,
                                                next_pg,
                                            );
                                            self.dirty = true;
                                        }
                                        continue;
                                    }
                                }
                                if !self.images.is_empty() {
                                    self.img_idx = (self.img_idx + 1) % self.images.len();
                                    self.dirty = true;
                                }
                            }
                            b'[' | b'p' => {
                                if let Some(pdf_path) = self.pdf_path.clone() {
                                    if self.pdf_pages > 1 {
                                        let prev_pg = self.pdf_page.saturating_sub(1).max(1);
                                        if prev_pg != self.pdf_page {
                                            self.pdf_page = prev_pg;
                                            self.subtitle =
                                                format!("Pág {}/{}", prev_pg, self.pdf_pages);
                                            self.spawn_render_pdf_page(
                                                self.gen,
                                                pdf_path,
                                                prev_pg,
                                            );
                                            self.dirty = true;
                                        }
                                        continue;
                                    }
                                }
                                if !self.images.is_empty() {
                                    self.img_idx =
                                        (self.img_idx + self.images.len() - 1) % self.images.len();
                                    self.dirty = true;
                                }
                            }
                            b'x' => {
                                let _ = self.py_tx.send(PyJob::Reset);
                                self.subtitle = "worker reiniciado".into();
                                self.dirty = true;
                            }
                            _ => {}
                        }
                    }
                }
            }
        }

        let _ = self.py_tx.send(PyJob::Quit);
        if self.kitty_has_img {
            let _ = write!(stdout, "{}", kitty_clear_seq());
        }
        let _ = write!(stdout, "\x1b[?25h\x1b[?1049l");
        let _ = stdout.flush();
        if let Some(attrs) = old_attrs {
            unsafe {
                libc::tcsetattr(fd, libc::TCSANOW, &attrs);
            }
        }
        let _ = fs::remove_file(&self.sock_path);
        if self.wake_r >= 0 {
            unsafe {
                libc::close(self.wake_r);
                libc::close(self.wake_w);
            }
        }
    }
}
