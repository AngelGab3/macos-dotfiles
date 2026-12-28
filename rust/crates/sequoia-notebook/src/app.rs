use crate::adapter::{
    add_source_auto, check_auth, create_notebook, create_studio, delete_notebook, delete_source,
    download_studio, downloads_cache_dir, export_to_obsidian, list_notebooks, list_sources,
    list_studio, nlm_bin, notebook_web_url, query_notebook, rename_notebook, render_mindmap_tree,
    ChatMessage, NotebookItem, SourceItem, StudioArtifact,
};
use crate::theme::{
    bg, display_width, fg, pad_vis, pad_vis_center, truncate_vis, wrap_text, ACCENT_AHEAD,
    ACCENT_CLEAN, ACCENT_DIRTY, ACCENT_ERR, BG_HEADER, BG_MODAL, BG_SELECTED, BOLD, BORDER_ACTIVE,
    BORDER_SUBTLE, DEFAULT_BG, FG_FAINT, FG_MUTED, FG_PRIMARY, FG_SECONDARY, RESET,
};
use chrono::Local;
use std::collections::HashMap;
use std::io::{self, Write};
use std::os::fd::RawFd;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CenterTab {
    Sources,
    Chat,
    Studio,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum ModalKind {
    CreateNotebook,
    RenameNotebook,
    DeleteNotebook,
    AddSource,
    AskQuestion,
    PickNotebookForSource,
    Help,
}

#[derive(Debug, Clone)]
struct ModalState {
    kind: ModalKind,
    title: String,
    input: String,
    cursor: usize,
    pick_idx: usize,
}

#[derive(Debug, Clone)]
struct ClickRegion {
    row: usize,
    col_start: usize,
    col_end: usize,
    kind: &'static str,
    index: usize,
}

enum BgEvent {
    AuthChecked(bool, String),
    NotebooksLoaded(Result<Vec<NotebookItem>, String>),
    SourcesLoaded(String, Result<Vec<SourceItem>, String>),
    StudioLoaded(String, Result<Vec<StudioArtifact>, String>),
    QueryDone(String, Result<ChatMessage, String>),
    MindmapPreviewReady(String, Vec<String>),
    AudioReadyToPlay(Result<PathBuf, String>),
    OpDone(bool, String, bool), // ok, msg, reload_notebook
    NotebookCreated(Result<NotebookItem, String>),
}

enum InputEvent {
    Key(String),
    Mouse(u32, usize, usize, char),
}

const STUDIO_ACTIONS: [(&str, &str, &str); 6] = [
    ("audio", "Audio Overview (podcast)", "Genera y reproduce con mpv"),
    ("flashcards", "Flashcards", "Exporta a ~/Notes/notebooklm"),
    ("quiz", "Quiz de estudio", "Exporta preguntas en Markdown"),
    ("mindmap", "Mind Map", "Árbol navegable en inspector"),
    ("study_guide", "Guía de estudio", "Resumen estructurado en MD"),
    ("briefing", "Briefing Doc", "Síntesis ejecutiva en MD"),
];

fn set_raw_mode(fd: RawFd) -> Option<libc::termios> {
    let mut old: libc::termios = unsafe { std::mem::zeroed() };
    if unsafe { libc::tcgetattr(fd, &mut old) } != 0 {
        return None;
    }
    let mut raw = old;
    unsafe { libc::cfmakeraw(&mut raw) };
    if unsafe { libc::tcsetattr(fd, libc::TCSADRAIN, &mut raw) } != 0 {
        return None;
    }
    Some(old)
}

fn restore_term(fd: RawFd, old: &libc::termios) {
    unsafe {
        libc::tcsetattr(fd, libc::TCSADRAIN, old);
    }
}

fn wake_pipe(fd: RawFd) {
    if fd >= 0 {
        let b = *b"1";
        unsafe {
            libc::write(fd, b.as_ptr() as *const libc::c_void, 1);
        }
    }
}

fn get_terminal_size() -> (usize, usize) {
    let mut ws: libc::winsize = unsafe { std::mem::zeroed() };
    let rc = unsafe { libc::ioctl(libc::STDOUT_FILENO, libc::TIOCGWINSZ, &mut ws) };
    if rc == 0 && ws.ws_col > 0 && ws.ws_row > 0 {
        (ws.ws_col as usize, ws.ws_row as usize)
    } else {
        (132, 36)
    }
}

fn char_to_byte_idx(s: &str, char_idx: usize) -> usize {
    s.char_indices()
        .nth(char_idx)
        .map(|(b, _)| b)
        .unwrap_or(s.len())
}

pub struct SequoiaNotebook {
    headless: bool,
    running: bool,
    dirty: bool,
    pending_add_source: Option<String>,

    auth_ok: bool,
    auth_note: String,
    notebooks: Vec<NotebookItem>,
    nb_idx: usize,
    nb_scroll: usize,

    tab: CenterTab,
    sources_map: HashMap<String, Vec<SourceItem>>,
    source_idx: usize,
    studio_map: HashMap<String, Vec<StudioArtifact>>,
    studio_idx: usize,
    chat_map: HashMap<String, Vec<ChatMessage>>,
    conv_ids: HashMap<String, String>,
    chat_scroll: usize,
    mindmap_lines: Vec<String>,

    modal: Option<ModalState>,
    busy_msg: String,
    status_msg: String,
    status_color: &'static str,
    status_until: Option<Instant>,
    click_regions: Vec<ClickRegion>,

    wake_r: RawFd,
    wake_w: RawFd,
    orig_termios: Option<libc::termios>,
    tx: Sender<BgEvent>,
    rx: Receiver<BgEvent>,
}

impl SequoiaNotebook {
    pub fn new(pending_add_source: Option<String>, headless: bool) -> Self {
        let (wake_r, wake_w) = if headless {
            (-1, -1)
        } else {
            let mut fds = [0 as RawFd; 2];
            if unsafe { libc::pipe(fds.as_mut_ptr()) } == 0 {
                unsafe {
                    libc::fcntl(fds[0], libc::F_SETFL, libc::O_NONBLOCK);
                    libc::fcntl(fds[1], libc::F_SETFL, libc::O_NONBLOCK);
                }
                (fds[0], fds[1])
            } else {
                (-1, -1)
            }
        };
        let (tx, rx) = mpsc::channel();
        let mut app = Self {
            headless,
            running: true,
            dirty: true,
            pending_add_source,
            auth_ok: false,
            auth_note: if headless {
                "Modo vista previa".into()
            } else {
                "Verificando sesión…".into()
            },
            notebooks: Vec::new(),
            nb_idx: 0,
            nb_scroll: 0,
            tab: CenterTab::Sources,
            sources_map: HashMap::new(),
            source_idx: 0,
            studio_map: HashMap::new(),
            studio_idx: 0,
            chat_map: HashMap::new(),
            conv_ids: HashMap::new(),
            chat_scroll: 0,
            mindmap_lines: Vec::new(),
            modal: None,
            busy_msg: String::new(),
            status_msg: String::new(),
            status_color: FG_MUTED,
            status_until: None,
            click_regions: Vec::new(),
            wake_r,
            wake_w,
            orig_termios: None,
            tx,
            rx,
        };
        if !headless {
            app.refresh_all();
        }
        app
    }

    fn set_status(&mut self, msg: impl Into<String>, color: &'static str, secs: f64) {
        self.status_msg = msg.into();
        self.status_color = color;
        self.status_until = Some(Instant::now() + Duration::from_secs_f64(secs));
        self.dirty = true;
    }

    fn current_nb(&self) -> Option<&NotebookItem> {
        self.notebooks.get(self.nb_idx)
    }

    fn refresh_all(&mut self) {
        self.busy_msg = "Conectando con NotebookLM…".into();
        self.dirty = true;
        let tx = self.tx.clone();
        let w = self.wake_w;
        thread::spawn(move || {
            let (ok, note) = check_auth();
            let _ = tx.send(BgEvent::AuthChecked(ok, note));
            if ok {
                let res = list_notebooks();
                let _ = tx.send(BgEvent::NotebooksLoaded(res));
            }
            wake_pipe(w);
        });
    }

    fn load_notebook_details(&mut self, nb_id: &str) {
        let id1 = nb_id.to_string();
        let id2 = nb_id.to_string();
        let tx1 = self.tx.clone();
        let tx2 = self.tx.clone();
        let w = self.wake_w;
        thread::spawn(move || {
            let res = list_sources(&id1);
            let _ = tx1.send(BgEvent::SourcesLoaded(id1, res));
            wake_pipe(w);
        });
        thread::spawn(move || {
            let res = list_studio(&id2);
            let _ = tx2.send(BgEvent::StudioLoaded(id2, res));
            wake_pipe(w);
        });
    }

    fn run_external_tui(&mut self, program: &str, args: &[&str]) {
        if self.headless {
            return;
        }
        let mut raw_saved: libc::termios = unsafe { std::mem::zeroed() };
        let has_tty = unsafe { libc::tcgetattr(libc::STDIN_FILENO, &mut raw_saved) } == 0;
        let mut stdout = io::stdout();
        let _ = write!(stdout, "\x1b[?1006l\x1b[?1000l\x1b[?25h\x1b[?1049l");
        let _ = stdout.flush();
        if let Some(orig) = self.orig_termios {
            restore_term(libc::STDIN_FILENO, &orig);
        }
        let _ = Command::new(program).args(args).status();
        if has_tty {
            unsafe {
                libc::tcsetattr(libc::STDIN_FILENO, libc::TCSADRAIN, &raw_saved);
            }
        }
        let _ = write!(stdout, "\x1b[?1049h\x1b[?25l\x1b[?1000h\x1b[?1006h");
        let _ = stdout.flush();
        self.dirty = true;
    }

    fn launch_login(&mut self) {
        let bin = nlm_bin();
        self.run_external_tui(&bin, &["login"]);
        self.refresh_all();
    }

    fn drain_bg(&mut self) {
        while let Ok(ev) = self.rx.try_recv() {
            match ev {
                BgEvent::AuthChecked(ok, note) => {
                    self.auth_ok = ok;
                    self.auth_note = note;
                    if !ok {
                        self.busy_msg.clear();
                    }
                    self.dirty = true;
                }
                BgEvent::NotebooksLoaded(res) => {
                    self.busy_msg.clear();
                    match res {
                        Ok(list) => {
                            self.notebooks = list;
                            self.nb_idx = self.nb_idx.min(self.notebooks.len().saturating_sub(1));
                            if let Some(nb) = self.current_nb().cloned() {
                                self.load_notebook_details(&nb.id);
                            }
                            if self.pending_add_source.is_some() && !self.notebooks.is_empty() {
                                self.modal = Some(ModalState {
                                    kind: ModalKind::PickNotebookForSource,
                                    title: "Añadir fuente al cuaderno…".into(),
                                    input: String::new(),
                                    cursor: 0,
                                    pick_idx: 0,
                                });
                            }
                        }
                        Err(e) => self.set_status(e, ACCENT_ERR, 5.0),
                    }
                    self.dirty = true;
                }
                BgEvent::SourcesLoaded(nb_id, res) => {
                    if let Ok(list) = res {
                        self.sources_map.insert(nb_id, list);
                        self.dirty = true;
                    }
                }
                BgEvent::StudioLoaded(nb_id, res) => {
                    if let Ok(list) = res {
                        self.studio_map.insert(nb_id, list);
                        self.dirty = true;
                    }
                }
                BgEvent::NotebookCreated(res) => {
                    self.busy_msg.clear();
                    match res {
                        Ok(nb) => {
                            self.set_status(format!("✓ Cuaderno creado: {}", nb.title), ACCENT_CLEAN, 4.0);
                            self.notebooks.insert(0, nb.clone());
                            self.nb_idx = 0;
                            self.load_notebook_details(&nb.id);
                        }
                        Err(e) => self.set_status(e, ACCENT_ERR, 5.0),
                    }
                    self.dirty = true;
                }
                BgEvent::QueryDone(nb_id, res) => {
                    self.busy_msg.clear();
                    match res {
                        Ok(msg) => {
                            if let Some(cid) = msg.conversation_id.clone() {
                                self.conv_ids.insert(nb_id.clone(), cid);
                            }
                            self.chat_map.entry(nb_id).or_default().push(msg);
                            self.tab = CenterTab::Chat;
                            self.chat_scroll = usize::MAX;
                        }
                        Err(e) => self.set_status(e, ACCENT_ERR, 5.5),
                    }
                    self.dirty = true;
                }
                BgEvent::MindmapPreviewReady(_nb_id, lines) => {
                    self.busy_msg.clear();
                    self.mindmap_lines = lines;
                    self.set_status("✓ Mind Map cargado en inspector", ACCENT_CLEAN, 3.5);
                    self.dirty = true;
                }
                BgEvent::AudioReadyToPlay(res) => {
                    self.busy_msg.clear();
                    match res {
                        Ok(path) => {
                            let p_s = path.to_string_lossy().into_owned();
                            self.run_external_tui("mpv", &[&p_s]);
                            self.set_status("Reproducción finalizada", FG_MUTED, 3.0);
                        }
                        Err(e) => self.set_status(e, ACCENT_ERR, 5.0),
                    }
                    self.dirty = true;
                }
                BgEvent::OpDone(ok, msg, reload) => {
                    self.busy_msg.clear();
                    self.set_status(msg, if ok { ACCENT_CLEAN } else { ACCENT_ERR }, 4.5);
                    if reload {
                        if let Some(nb) = self.current_nb().cloned() {
                            self.load_notebook_details(&nb.id);
                        } else {
                            self.refresh_all();
                        }
                    }
                }
            }
        }
    }

    fn handle_key(&mut self, key: &str) {
        if self.modal.is_some() {
            self.handle_modal_key(key);
            return;
        }
        match key {
            "q" | "CTRL_C" => self.running = false,
            "?" => {
                self.modal = Some(ModalState {
                    kind: ModalKind::Help,
                    title: "Atajos · Sequoia NotebookLM".into(),
                    input: String::new(),
                    cursor: 0,
                    pick_idx: 0,
                });
                self.dirty = true;
            }
            "L" => self.launch_login(),
            "r" | "R" => self.refresh_all(),
            "1" => {
                self.tab = CenterTab::Sources;
                self.dirty = true;
            }
            "2" => {
                self.tab = CenterTab::Chat;
                self.dirty = true;
            }
            "3" => {
                self.tab = CenterTab::Studio;
                self.dirty = true;
            }
            "TAB" => {
                self.tab = match self.tab {
                    CenterTab::Sources => CenterTab::Chat,
                    CenterTab::Chat => CenterTab::Studio,
                    CenterTab::Studio => CenterTab::Sources,
                };
                self.dirty = true;
            }
            "o" => {
                if let Some(nb) = self.current_nb() {
                    let url = notebook_web_url(&nb.id);
                    let _ = Command::new("open")
                        .arg(&url)
                        .stdin(Stdio::null())
                        .stdout(Stdio::null())
                        .stderr(Stdio::null())
                        .spawn();
                    self.set_status("Abriendo cuaderno en navegador…", ACCENT_AHEAD, 3.0);
                }
            }
            "a" => {
                if self.tab == CenterTab::Sources && self.current_nb().is_some() {
                    self.modal = Some(ModalState {
                        kind: ModalKind::AddSource,
                        title: "Añadir fuente (ruta, URL, YouTube o texto)".into(),
                        input: String::new(),
                        cursor: 0,
                        pick_idx: 0,
                    });
                } else {
                    self.modal = Some(ModalState {
                        kind: ModalKind::CreateNotebook,
                        title: "Nuevo cuaderno de NotebookLM".into(),
                        input: String::new(),
                        cursor: 0,
                        pick_idx: 0,
                    });
                }
                self.dirty = true;
            }
            "n" => {
                self.modal = Some(ModalState {
                    kind: ModalKind::CreateNotebook,
                    title: "Nuevo cuaderno de NotebookLM".into(),
                    input: String::new(),
                    cursor: 0,
                    pick_idx: 0,
                });
                self.dirty = true;
            }
            "e" => self.handle_export(),
            "i" | "ENTER" => {
                if self.tab == CenterTab::Chat && self.current_nb().is_some() {
                    self.modal = Some(ModalState {
                        kind: ModalKind::AskQuestion,
                        title: "Preguntar al cuaderno (NotebookLM)".into(),
                        input: String::new(),
                        cursor: 0,
                        pick_idx: 0,
                    });
                    self.dirty = true;
                } else if self.tab == CenterTab::Studio && key == "ENTER" {
                    self.trigger_studio_selected(false);
                }
            }
            "g" => {
                if self.tab == CenterTab::Studio {
                    self.trigger_studio_selected(true);
                }
            }
            "p" => {
                if let Some(nb) = self.current_nb().cloned() {
                    self.busy_msg = "Descargando Audio Overview…".into();
                    self.dirty = true;
                    let tx = self.tx.clone();
                    let w = self.wake_w;
                    thread::spawn(move || {
                        let out = download_studio(&nb.id, None, "audio", &downloads_cache_dir());
                        let _ = tx.send(BgEvent::AudioReadyToPlay(out));
                        wake_pipe(w);
                    });
                }
            }
            "SPACE" => {
                if self.tab == CenterTab::Sources {
                    if let Some(nb_id) = self.current_nb().map(|n| n.id.clone()) {
                        if let Some(list) = self.sources_map.get_mut(&nb_id) {
                            if let Some(s) = list.get_mut(self.source_idx) {
                                s.selected = !s.selected;
                                self.dirty = true;
                            }
                        }
                    }
                }
            }
            "x" => {
                if self.tab == CenterTab::Sources {
                    if let Some(nb_id) = self.current_nb().map(|n| n.id.clone()) {
                        let sid = self
                            .sources_map
                            .get(&nb_id)
                            .and_then(|l| l.get(self.source_idx))
                            .map(|s| s.id.clone());
                        if let Some(source_id) = sid {
                            self.busy_msg = "Eliminando fuente…".into();
                            self.dirty = true;
                            let tx = self.tx.clone();
                            let w = self.wake_w;
                            thread::spawn(move || {
                                let res = delete_source(&nb_id, &source_id);
                                let _ = tx.send(match res {
                                    Ok(m) => BgEvent::OpDone(true, m, true),
                                    Err(e) => BgEvent::OpDone(false, e, false),
                                });
                                wake_pipe(w);
                            });
                        }
                    }
                } else if let Some(nb) = self.current_nb() {
                    self.modal = Some(ModalState {
                        kind: ModalKind::DeleteNotebook,
                        title: "Eliminar cuaderno".into(),
                        input: nb.title.clone(),
                        cursor: 0,
                        pick_idx: 0,
                    });
                    self.dirty = true;
                }
            }
            "R" => {}
            "M" => {
                if let Some(nb) = self.current_nb() {
                    let c = nb.title.chars().count();
                    self.modal = Some(ModalState {
                        kind: ModalKind::RenameNotebook,
                        title: "Renombrar cuaderno".into(),
                        input: nb.title.clone(),
                        cursor: c,
                        pick_idx: 0,
                    });
                    self.dirty = true;
                }
            }
            "j" | "DOWN" => {
                match self.tab {
                    CenterTab::Sources => {
                        let n = self
                            .current_nb()
                            .and_then(|nb| self.sources_map.get(&nb.id))
                            .map(|l| l.len())
                            .unwrap_or(0);
                        if n > 0 {
                            self.source_idx = (self.source_idx + 1).min(n - 1);
                        }
                    }
                    CenterTab::Chat => {
                        self.chat_scroll = self.chat_scroll.saturating_add(2);
                    }
                    CenterTab::Studio => {
                        let total = STUDIO_ACTIONS.len();
                        self.studio_idx = (self.studio_idx + 1).min(total - 1);
                    }
                }
                self.dirty = true;
            }
            "k" | "UP" => {
                match self.tab {
                    CenterTab::Sources => self.source_idx = self.source_idx.saturating_sub(1),
                    CenterTab::Chat => self.chat_scroll = self.chat_scroll.saturating_sub(2),
                    CenterTab::Studio => self.studio_idx = self.studio_idx.saturating_sub(1),
                }
                self.dirty = true;
            }
            "J" | "]" => {
                if !self.notebooks.is_empty() {
                    self.nb_idx = (self.nb_idx + 1).min(self.notebooks.len() - 1);
                    self.source_idx = 0;
                    self.chat_scroll = 0;
                    if let Some(nb) = self.current_nb().cloned() {
                        self.load_notebook_details(&nb.id);
                    }
                    self.dirty = true;
                }
            }
            "K" | "[" => {
                if self.nb_idx > 0 {
                    self.nb_idx -= 1;
                    self.source_idx = 0;
                    self.chat_scroll = 0;
                    if let Some(nb) = self.current_nb().cloned() {
                        self.load_notebook_details(&nb.id);
                    }
                    self.dirty = true;
                }
            }
            _ => {}
        }
    }

    fn trigger_studio_selected(&mut self, force_generate: bool) {
        let Some(nb) = self.current_nb().cloned() else {
            return;
        };
        let (kind, label, _) = STUDIO_ACTIONS[self.studio_idx];
        if !force_generate && kind == "mindmap" {
            self.busy_msg = "Descargando Mind Map…".into();
            self.dirty = true;
            let tx = self.tx.clone();
            let w = self.wake_w;
            thread::spawn(move || {
                match download_studio(&nb.id, None, "mindmap", &downloads_cache_dir()) {
                    Ok(path) => {
                        let raw = std::fs::read_to_string(&path).unwrap_or_default();
                        let lines = render_mindmap_tree(&raw);
                        let _ = tx.send(BgEvent::MindmapPreviewReady(nb.id, lines));
                    }
                    Err(e) => {
                        let _ = tx.send(BgEvent::OpDone(false, e, false));
                    }
                }
                wake_pipe(w);
            });
            return;
        }
        if !force_generate && kind == "audio" {
            self.busy_msg = "Descargando Audio Overview…".into();
            self.dirty = true;
            let tx = self.tx.clone();
            let w = self.wake_w;
            thread::spawn(move || {
                let out = download_studio(&nb.id, None, "audio", &downloads_cache_dir());
                let _ = tx.send(BgEvent::AudioReadyToPlay(out));
                wake_pipe(w);
            });
            return;
        }
        self.busy_msg = format!("Generando {}…", label);
        self.dirty = true;
        let kind_s = kind.to_string();
        let tx = self.tx.clone();
        let w = self.wake_w;
        thread::spawn(move || {
            let res = create_studio(&nb.id, &kind_s, None);
            let _ = tx.send(match res {
                Ok(m) => BgEvent::OpDone(true, m, true),
                Err(e) => BgEvent::OpDone(false, e, false),
            });
            wake_pipe(w);
        });
    }

    fn handle_export(&mut self) {
        let Some(nb) = self.current_nb().cloned() else {
            return;
        };
        if self.tab == CenterTab::Chat {
            let msgs = self.chat_map.get(&nb.id).cloned().unwrap_or_default();
            if msgs.is_empty() {
                self.set_status("No hay conversación para exportar", ACCENT_DIRTY, 3.0);
                return;
            }
            let mut body = String::new();
            for m in &msgs {
                let role = if m.role == "user" { "Pregunta" } else { "NotebookLM" };
                body.push_str(&format!("## {} ({})\n\n{}\n\n", role, m.timestamp, m.content));
                if !m.citations.is_empty() {
                    body.push_str("### Citas\n");
                    for c in &m.citations {
                        body.push_str(&format!("- {}\n", c));
                    }
                    body.push('\n');
                }
            }
            match export_to_obsidian(&nb.title, &body, "chat") {
                Ok(p) => self.set_status(format!("✓ Exportado a {}", p.display()), ACCENT_CLEAN, 5.0),
                Err(e) => self.set_status(e, ACCENT_ERR, 5.0),
            }
        } else if self.tab == CenterTab::Studio {
            let (kind, _, _) = STUDIO_ACTIONS[self.studio_idx];
            if kind == "audio" {
                self.set_status("Pulsa p para descargar y reproducir el audio", ACCENT_AHEAD, 3.5);
                return;
            }
            self.busy_msg = format!("Exportando {} a ~/Notes/notebooklm…", kind);
            self.dirty = true;
            let kind_s = kind.to_string();
            let tx = self.tx.clone();
            let w = self.wake_w;
            thread::spawn(move || {
                let res = download_studio(&nb.id, None, &kind_s, &downloads_cache_dir())
                    .and_then(|p| {
                        let raw = std::fs::read_to_string(&p).unwrap_or_default();
                        let content = if kind_s == "mindmap" {
                            render_mindmap_tree(&raw).join("\n")
                        } else {
                            raw
                        };
                        export_to_obsidian(&nb.title, &content, &kind_s)
                    });
                let _ = tx.send(match res {
                    Ok(path) => BgEvent::OpDone(true, format!("✓ Exportado: {}", path.display()), false),
                    Err(e) => BgEvent::OpDone(false, e, false),
                });
                wake_pipe(w);
            });
        }
    }

    fn handle_modal_key(&mut self, key: &str) {
        let Some(m) = self.modal.clone() else {
            return;
        };
        if m.kind == ModalKind::Help {
            if matches!(key, "ESC" | "ENTER" | "q" | "?") {
                self.modal = None;
                self.dirty = true;
            }
            return;
        }
        if m.kind == ModalKind::DeleteNotebook {
            match key {
                "ESC" | "n" | "N" => {
                    self.modal = None;
                    self.dirty = true;
                }
                "ENTER" | "y" | "Y" => {
                    self.modal = None;
                    if let Some(nb) = self.current_nb().cloned() {
                        self.busy_msg = format!("Eliminando '{}'…", nb.title);
                        self.dirty = true;
                        let tx = self.tx.clone();
                        let w = self.wake_w;
                        thread::spawn(move || {
                            let res = delete_notebook(&nb.id);
                            let _ = tx.send(match res {
                                Ok(msg) => BgEvent::OpDone(true, msg, true),
                                Err(e) => BgEvent::OpDone(false, e, false),
                            });
                            wake_pipe(w);
                        });
                    }
                }
                _ => {}
            }
            return;
        }
        if m.kind == ModalKind::PickNotebookForSource {
            match key {
                "ESC" | "q" => {
                    self.modal = None;
                    self.pending_add_source = None;
                    self.dirty = true;
                }
                "j" | "DOWN" => {
                    if let Some(ref mut md) = self.modal {
                        if !self.notebooks.is_empty() {
                            md.pick_idx = (md.pick_idx + 1).min(self.notebooks.len() - 1);
                        }
                    }
                    self.dirty = true;
                }
                "k" | "UP" => {
                    if let Some(ref mut md) = self.modal {
                        md.pick_idx = md.pick_idx.saturating_sub(1);
                    }
                    self.dirty = true;
                }
                "ENTER" => {
                    self.modal = None;
                    if let (Some(src), Some(nb)) =
                        (self.pending_add_source.take(), self.notebooks.get(m.pick_idx).cloned())
                    {
                        self.nb_idx = m.pick_idx;
                        self.busy_msg = format!("Añadiendo fuente a '{}'…", nb.title);
                        self.dirty = true;
                        let tx = self.tx.clone();
                        let w = self.wake_w;
                        thread::spawn(move || {
                            let res = add_source_auto(&nb.id, &src);
                            let _ = tx.send(match res {
                                Ok(msg) => BgEvent::OpDone(true, msg, true),
                                Err(e) => BgEvent::OpDone(false, e, false),
                            });
                            wake_pipe(w);
                        });
                    }
                }
                _ => {}
            }
            return;
        }

        // Text-input modals
        match key {
            "ESC" => {
                self.modal = None;
                self.dirty = true;
            }
            "ENTER" => {
                self.modal = None;
                let text = m.input.trim().to_string();
                if text.is_empty() {
                    return;
                }
                let tx = self.tx.clone();
                let w = self.wake_w;
                match m.kind {
                    ModalKind::CreateNotebook => {
                        self.busy_msg = format!("Creando cuaderno '{}'…", text);
                        self.dirty = true;
                        thread::spawn(move || {
                            let _ = tx.send(BgEvent::NotebookCreated(create_notebook(&text)));
                            wake_pipe(w);
                        });
                    }
                    ModalKind::RenameNotebook => {
                        if let Some(nb) = self.current_nb().cloned() {
                            self.busy_msg = "Renombrando cuaderno…".into();
                            self.dirty = true;
                            thread::spawn(move || {
                                let res = rename_notebook(&nb.id, &text);
                                let _ = tx.send(match res {
                                    Ok(msg) => BgEvent::OpDone(true, msg, true),
                                    Err(e) => BgEvent::OpDone(false, e, false),
                                });
                                wake_pipe(w);
                            });
                        }
                    }
                    ModalKind::AddSource => {
                        if let Some(nb) = self.current_nb().cloned() {
                            self.busy_msg = "Añadiendo fuente…".into();
                            self.dirty = true;
                            thread::spawn(move || {
                                let res = add_source_auto(&nb.id, &text);
                                let _ = tx.send(match res {
                                    Ok(msg) => BgEvent::OpDone(true, msg, true),
                                    Err(e) => BgEvent::OpDone(false, e, false),
                                });
                                wake_pipe(w);
                            });
                        }
                    }
                    ModalKind::AskQuestion => {
                        if let Some(nb) = self.current_nb().cloned() {
                            self.chat_map.entry(nb.id.clone()).or_default().push(ChatMessage {
                                role: "user".into(),
                                content: text.clone(),
                                citations: Vec::new(),
                                timestamp: Local::now().format("%H:%M").to_string(),
                                conversation_id: None,
                            });
                            let sids: Vec<String> = self
                                .sources_map
                                .get(&nb.id)
                                .map(|list| {
                                    let all_on = list.iter().all(|s| s.selected);
                                    if all_on {
                                        Vec::new()
                                    } else {
                                        list.iter().filter(|s| s.selected).map(|s| s.id.clone()).collect()
                                    }
                                })
                                .unwrap_or_default();
                            let conv = self.conv_ids.get(&nb.id).cloned();
                            self.busy_msg = "Consultando a NotebookLM…".into();
                            self.dirty = true;
                            thread::spawn(move || {
                                let sid_slice = if sids.is_empty() { None } else { Some(sids.as_slice()) };
                                let res = query_notebook(&nb.id, &text, sid_slice, conv.as_deref());
                                let _ = tx.send(BgEvent::QueryDone(nb.id, res));
                                wake_pipe(w);
                            });
                        }
                    }
                    _ => {}
                }
            }
            "BACKSPACE" => {
                if let Some(ref mut md) = self.modal {
                    if md.cursor > 0 {
                        let s = char_to_byte_idx(&md.input, md.cursor - 1);
                        let e = char_to_byte_idx(&md.input, md.cursor);
                        md.input.replace_range(s..e, "");
                        md.cursor -= 1;
                    }
                }
                self.dirty = true;
            }
            "LEFT" => {
                if let Some(ref mut md) = self.modal {
                    md.cursor = md.cursor.saturating_sub(1);
                }
                self.dirty = true;
            }
            "RIGHT" => {
                if let Some(ref mut md) = self.modal {
                    md.cursor = (md.cursor + 1).min(md.input.chars().count());
                }
                self.dirty = true;
            }
            "SPACE" => {
                if let Some(ref mut md) = self.modal {
                    let b = char_to_byte_idx(&md.input, md.cursor);
                    md.input.insert(b, ' ');
                    md.cursor += 1;
                }
                self.dirty = true;
            }
            k if k.chars().count() == 1 && k.chars().next().unwrap() >= ' ' => {
                if let Some(ref mut md) = self.modal {
                    let b = char_to_byte_idx(&md.input, md.cursor);
                    md.input.insert_str(b, k);
                    md.cursor += 1;
                }
                self.dirty = true;
            }
            _ => {}
        }
    }

    fn handle_mouse(&mut self, btn: u32, col: usize, row: usize, kind: char) {
        if self.modal.is_some() || kind != 'M' || btn != 0 {
            return;
        }
        let regions = self.click_regions.clone();
        for reg in regions {
            if row == reg.row && col >= reg.col_start && col <= reg.col_end {
                match reg.kind {
                    "nb" if reg.index < self.notebooks.len() => {
                        self.nb_idx = reg.index;
                        self.source_idx = 0;
                        self.chat_scroll = 0;
                        if let Some(nb) = self.current_nb().cloned() {
                            self.load_notebook_details(&nb.id);
                        }
                        self.dirty = true;
                        return;
                    }
                    "tab" => {
                        self.tab = match reg.index {
                            0 => CenterTab::Sources,
                            1 => CenterTab::Chat,
                            _ => CenterTab::Studio,
                        };
                        self.dirty = true;
                        return;
                    }
                    _ => {}
                }
            }
        }
    }

    pub fn render_frame_to_str(&mut self, total_w: usize, total_h: usize) -> String {
        self.click_regions.clear();
        let body_h = total_h.saturating_sub(2).max(4);
        let left_w = 26.min(total_w / 4).max(18);
        let right_w = 34.min(total_w / 3).max(22);
        let center_w = total_w.saturating_sub(left_w + right_w + 2).max(24);

        // Header
        let auth_badge = if self.auth_ok {
            format!("{}● Sesión activa{}", fg(ACCENT_CLEAN), RESET)
        } else {
            format!("{}○ {} (L: login){}", fg(ACCENT_DIRTY), truncate_vis(&self.auth_note, 30), RESET)
        };
        let nb_title = self
            .current_nb()
            .map(|n| n.title.as_str())
            .unwrap_or("Sin cuaderno");
        let h_left = format!(
            "{}{}{} \u{f0eb}  Sequoia NotebookLM  {}·  {}{}{}",
            bg(BG_HEADER),
            BOLD,
            fg(FG_PRIMARY),
            fg(FG_FAINT),
            fg(FG_SECONDARY),
            truncate_vis(nb_title, total_w.saturating_sub(52).max(10)),
            RESET
        );
        let h_gap = total_w
            .saturating_sub(display_width(&h_left) + display_width(&auth_badge) + 1)
            .max(1);
        let header = format!(
            "{}{}{}{}{} {}",
            bg(BG_HEADER),
            h_left,
            bg(BG_HEADER),
            " ".repeat(h_gap),
            auth_badge,
            RESET
        );

        // Left pane: Notebooks
        let mut left = Vec::with_capacity(body_h);
        left.push(pad_vis(&format!(" {}CUADERNOS ({}){}", fg(FG_FAINT), self.notebooks.len(), RESET), left_w));
        if self.notebooks.is_empty() {
            let msg = if self.auth_ok {
                "(Sin cuadernos · n)"
            } else {
                "Pulsa L para iniciar sesión"
            };
            left.push(pad_vis(&format!(" {}{}{}", fg(FG_MUTED), msg, RESET), left_w));
        } else {
            let list_h = body_h.saturating_sub(1);
            if self.nb_idx < self.nb_scroll {
                self.nb_scroll = self.nb_idx;
            } else if self.nb_idx >= self.nb_scroll + list_h {
                self.nb_scroll = self.nb_idx + 1 - list_h;
            }
            for off in 0..list_h {
                let idx = self.nb_scroll + off;
                if idx >= self.notebooks.len() {
                    break;
                }
                let nb = &self.notebooks[idx];
                let sel = idx == self.nb_idx;
                let fill = if sel { bg(BG_SELECTED) } else { String::new() };
                let cnt = format!("{}", nb.source_count);
                let nm = truncate_vis(&nb.title, left_w.saturating_sub(cnt.len() + 5).max(4));
                let l_str = format!(
                    "{} {}{}{}{}",
                    fill,
                    if sel { BOLD } else { "" },
                    fg(FG_PRIMARY),
                    nm,
                    RESET
                );
                let r_str = format!("{}{} {}", fg(FG_FAINT), cnt, RESET);
                let gap = left_w
                    .saturating_sub(display_width(&l_str) + display_width(&r_str))
                    .max(1);
                left.push(format!("{}{}{}{}{}", l_str, fill, " ".repeat(gap), r_str, RESET));
                self.click_regions.push(ClickRegion {
                    row: 3 + off,
                    col_start: 1,
                    col_end: left_w,
                    kind: "nb",
                    index: idx,
                });
            }
        }
        while left.len() < body_h {
            left.push(" ".repeat(left_w));
        }

        // Center pane: tabs + active content
        let mut center = Vec::with_capacity(body_h);
        let tabs = [
            (CenterTab::Sources, "1 Fuentes"),
            (CenterTab::Chat, "2 Chat"),
            (CenterTab::Studio, "3 Studio"),
        ];
        let mut tab_bar = String::from(" ");
        let mut cur_col = left_w + 3;
        for (i, (tk, label)) in tabs.iter().enumerate() {
            let active = *tk == self.tab;
            let seg = if active {
                format!("{}{} {} {}{}", bg(BG_SELECTED), BOLD, label, RESET, fg(FG_PRIMARY))
            } else {
                format!("{} {} {}", fg(FG_MUTED), label, RESET)
            };
            let sw = display_width(&seg);
            self.click_regions.push(ClickRegion {
                row: 2,
                col_start: cur_col,
                col_end: cur_col + sw,
                kind: "tab",
                index: i,
            });
            cur_col += sw + 2;
            tab_bar.push_str(&seg);
            tab_bar.push_str("  ");
        }
        center.push(pad_vis(&tab_bar, center_w));
        center.push(format!(
            "{}{}{}",
            fg(BORDER_SUBTLE),
            "─".repeat(center_w),
            RESET
        ));

        let c_body_h = body_h.saturating_sub(2);
        match self.tab {
            CenterTab::Sources => {
                let srcs = self
                    .current_nb()
                    .and_then(|n| self.sources_map.get(&n.id))
                    .cloned()
                    .unwrap_or_default();
                if srcs.is_empty() {
                    center.push(pad_vis(
                        &format!(" {}Sin fuentes · pulsa 'a' para añadir PDF, .md, URL o YouTube{}", fg(FG_MUTED), RESET),
                        center_w,
                    ));
                } else {
                    for (i, s) in srcs.iter().enumerate().take(c_body_h) {
                        let sel = i == self.source_idx;
                        let fill = if sel { bg(BG_SELECTED) } else { String::new() };
                        let chk = if s.selected { "●" } else { "○" };
                        let chk_col = if s.selected { ACCENT_CLEAN } else { FG_FAINT };
                        let right = format!("{}{} {}", fg(FG_FAINT), s.kind, RESET);
                        let nm = truncate_vis(&s.title, center_w.saturating_sub(display_width(&right) + 6).max(6));
                        let left_s = format!(
                            "{} {}{}{}{} {}{}{}{}",
                            fill,
                            fg(chk_col),
                            chk,
                            RESET,
                            fill,
                            if sel { BOLD } else { "" },
                            fg(FG_PRIMARY),
                            nm,
                            RESET
                        );
                        let gap = center_w
                            .saturating_sub(display_width(&left_s) + display_width(&right))
                            .max(1);
                        center.push(format!("{}{}{}{}{}", left_s, fill, " ".repeat(gap), right, RESET));
                    }
                }
            }
            CenterTab::Chat => {
                let msgs = self
                    .current_nb()
                    .and_then(|n| self.chat_map.get(&n.id))
                    .cloned()
                    .unwrap_or_default();
                let mut rendered = Vec::new();
                if msgs.is_empty() {
                    rendered.push(format!(" {}Chat directo con NotebookLM (no consume cuota de Antigravity).{}", fg(FG_MUTED), RESET));
                    rendered.push(String::new());
                    rendered.push(format!(" {}Pulsa Enter o 'i' para escribir una pregunta.{}", fg(ACCENT_AHEAD), RESET));
                    rendered.push(format!(" {}Pulsa 'e' para exportar la conversación a ~/Notes/notebooklm.{}", fg(FG_FAINT), RESET));
                } else {
                    for m in &msgs {
                        let (hdr, col) = if m.role == "user" {
                            (format!("Tú · {}", m.timestamp), ACCENT_AHEAD)
                        } else {
                            (format!("NotebookLM · {}", m.timestamp), ACCENT_CLEAN)
                        };
                        rendered.push(format!(" {}{}{}{}", BOLD, fg(col), hdr, RESET));
                        for wl in wrap_text(&m.content, center_w.saturating_sub(4)) {
                            rendered.push(format!("   {}{}{}", fg(FG_PRIMARY), wl, RESET));
                        }
                        if !m.citations.is_empty() {
                            rendered.push(format!(
                                "   {}Citas: {}{}",
                                fg(FG_FAINT),
                                truncate_vis(&m.citations.join(" · "), center_w.saturating_sub(10)),
                                RESET
                            ));
                        }
                        rendered.push(String::new());
                    }
                }
                let max_sc = rendered.len().saturating_sub(c_body_h);
                if self.chat_scroll > max_sc {
                    self.chat_scroll = max_sc;
                }
                for ln in rendered.into_iter().skip(self.chat_scroll).take(c_body_h) {
                    center.push(pad_vis(&ln, center_w));
                }
            }
            CenterTab::Studio => {
                for (i, &(_k, label, desc)) in STUDIO_ACTIONS.iter().enumerate() {
                    let sel = i == self.studio_idx;
                    let fill = if sel { bg(BG_SELECTED) } else { String::new() };
                    let line = format!(
                        "{} {}{}{}{}  {}{}{}",
                        fill,
                        if sel { BOLD } else { "" },
                        fg(FG_PRIMARY),
                        pad_vis(label, 28),
                        RESET,
                        fill,
                        fg(FG_MUTED),
                        desc
                    );
                    center.push(format!("{}{}", pad_vis(&line, center_w), RESET));
                }
                center.push(" ".repeat(center_w));
                center.push(pad_vis(&format!(" {}ARTEFACTOS EN ESTE CUADERNO{}", fg(FG_FAINT), RESET), center_w));
                let arts = self
                    .current_nb()
                    .and_then(|n| self.studio_map.get(&n.id))
                    .cloned()
                    .unwrap_or_default();
                if arts.is_empty() {
                    center.push(pad_vis(&format!(" {}(Ninguno aún · pulsa g para generar){}", fg(FG_MUTED), RESET), center_w));
                } else {
                    for a in arts.iter().take(c_body_h.saturating_sub(STUDIO_ACTIONS.len() + 2)) {
                        center.push(pad_vis(
                            &format!(
                                " {}•{} {} {}[{}]{}",
                                fg(ACCENT_AHEAD),
                                RESET,
                                truncate_vis(&a.title, center_w.saturating_sub(18)),
                                fg(FG_FAINT),
                                a.status,
                                RESET
                            ),
                            center_w,
                        ));
                    }
                }
            }
        }
        while center.len() < body_h {
            center.push(" ".repeat(center_w));
        }

        // Right pane: Inspector
        let mut right = Vec::with_capacity(body_h);
        right.push(pad_vis(&format!(" {}INSPECTOR{}", fg(FG_FAINT), RESET), right_w));
        right.push(format!(
            "{}{}{}",
            fg(BORDER_SUBTLE),
            "─".repeat(right_w),
            RESET
        ));
        if !self.mindmap_lines.is_empty() && self.tab == CenterTab::Studio {
            for ln in self.mindmap_lines.iter().take(body_h.saturating_sub(6)) {
                right.push(pad_vis(&format!(" {}{}{}", fg(FG_PRIMARY), ln, RESET), right_w));
            }
        } else {
            right.push(pad_vis(&format!(" {}Atajos rápidos{}", BOLD, RESET), right_w));
            let tips = [
                "1/2/3  Cambiar pestaña",
                "J/K    Cambiar cuaderno",
                "n      Nuevo cuaderno",
                "a      Añadir fuente",
                "Enter  Preguntar / ver",
                "g      Generar en Studio",
                "p      Oír audio (mpv)",
                "e      Exportar a Notes",
                "o      Abrir en Chrome",
                "L      Login NotebookLM",
                "r      Refrescar",
            ];
            for t in tips {
                right.push(pad_vis(&format!(" {}{}{}", fg(FG_SECONDARY), t, RESET), right_w));
            }
        }
        while right.len() < body_h {
            right.push(" ".repeat(right_w));
        }

        // Footer
        let left_status = if !self.busy_msg.is_empty() {
            format!(" {}⟳ {}{}", fg(ACCENT_AHEAD), self.busy_msg, RESET)
        } else if !self.status_msg.is_empty()
            && self.status_until.map(|u| Instant::now() < u).unwrap_or(false)
        {
            format!(" {}{}{}", fg(self.status_color), self.status_msg, RESET)
        } else {
            format!(" {}Backend: nlm (NotebookLM directo){}", fg(FG_MUTED), RESET)
        };
        let hints = format!("{}?:ayuda  o:web  L:login  q:salir {}", fg(FG_SECONDARY), RESET);
        let f_gap = total_w
            .saturating_sub(display_width(&left_status) + display_width(&hints))
            .max(1);
        let footer = format!("{}{}{}{}{}", bg(BG_HEADER), left_status, " ".repeat(f_gap), hints, RESET);

        let vsep = format!("{}│{}", fg(BORDER_SUBTLE), RESET);
        let mut rows = Vec::with_capacity(body_h + 2);
        rows.push(header);
        for i in 0..body_h {
            rows.push(format!("{}{}{}{}{}{}{}", DEFAULT_BG, left[i], vsep, center[i], vsep, right[i], RESET));
        }
        rows.push(footer);

        if let Some(ref m) = self.modal {
            rows = self.overlay_modal(rows, m, total_w, total_h);
        }

        let mut buf = String::with_capacity(total_w * total_h * 4);
        buf.push_str("\x1b[?2026h\x1b[H");
        for (i, line) in rows.iter().enumerate() {
            buf.push_str(&format!("\x1b[{};1H\x1b[2K{}", i + 1, line));
        }
        buf.push_str("\x1b[?2026l");
        buf
    }

    fn overlay_modal(&self, mut rows: Vec<String>, m: &ModalState, total_w: usize, total_h: usize) -> Vec<String> {
        let box_w = total_w.saturating_sub(6).min(64).max(28);
        let inner_w = box_w - 4;
        let mut body = Vec::new();
        match m.kind {
            ModalKind::Help => {
                for ln in [
                    "1 / 2 / 3 / Tab · Cambiar Fuentes / Chat / Studio",
                    "J / K o [ / ]   · Cambiar cuaderno",
                    "j / k           · Mover cursor / scroll chat",
                    "n / M / x       · Nuevo / Renombrar / Borrar cuaderno",
                    "a / Space / x   · Añadir / Filtrar / Borrar fuente",
                    "Enter / i       · Preguntar al cuaderno en Chat",
                    "g / p / e       · Generar / Oír audio (mpv) / Exportar",
                    "o / L / r / q   · Web / Login nlm / Refrescar / Salir",
                ] {
                    body.push(format!("{}{}{}", fg(FG_PRIMARY), ln, RESET));
                }
            }
            ModalKind::DeleteNotebook => {
                body.push(format!("{}¿Eliminar permanentemente?{}", fg(FG_PRIMARY), RESET));
                body.push(format!("{}{}{}{}", BOLD, fg(ACCENT_ERR), truncate_vis(&m.input, inner_w), RESET));
                body.push(String::new());
                body.push(format!("{}Enter/y: confirmar · Esc/n: cancelar{}", fg(FG_MUTED), RESET));
            }
            ModalKind::PickNotebookForSource => {
                if let Some(ref src) = self.pending_add_source {
                    body.push(format!("{}Fuente: {}{}", fg(FG_MUTED), truncate_vis(src, inner_w.saturating_sub(8)), RESET));
                    body.push(String::new());
                }
                for (i, nb) in self.notebooks.iter().enumerate().take(10) {
                    let sel = i == m.pick_idx;
                    let fill = if sel { bg(BG_SELECTED) } else { bg(BG_MODAL) };
                    body.push(format!(
                        "{}{}{}{}{}",
                        fill,
                        if sel { BOLD } else { "" },
                        fg(FG_PRIMARY),
                        pad_vis(&nb.title, inner_w),
                        RESET
                    ));
                }
            }
            _ => {
                let bidx = char_to_byte_idx(&m.input, m.cursor);
                let inp = format!("{}▏{}", &m.input[..bidx], &m.input[bidx..]);
                body.push(format!(
                    "{} {}{} {}",
                    bg(BG_SELECTED),
                    fg(FG_PRIMARY),
                    pad_vis(&inp, inner_w.saturating_sub(2)),
                    RESET
                ));
                body.push(String::new());
                body.push(format!("{}Enter: enviar · Esc: cancelar{}", fg(FG_MUTED), RESET));
            }
        }
        let mut box_lines = vec![
            format!("{}{}╭{}╮{}", bg(BG_MODAL), fg(BORDER_ACTIVE), "─".repeat(box_w - 2), RESET),
            format!("{}{}│{}{} {}{}{}", bg(BG_MODAL), fg(BORDER_ACTIVE), RESET, bg(BG_MODAL), BOLD, pad_vis_center(&m.title, inner_w), format!(" {}{}│{}", bg(BG_MODAL), fg(BORDER_ACTIVE), RESET)),
            format!("{}{}├{}┤{}", bg(BG_MODAL), fg(BORDER_SUBTLE), "─".repeat(box_w - 2), RESET),
        ];
        for b in body {
            box_lines.push(format!("{}{}│{}{} {} {}│{}", bg(BG_MODAL), fg(BORDER_ACTIVE), RESET, bg(BG_MODAL), pad_vis(&b, inner_w), fg(BORDER_ACTIVE), RESET));
        }
        box_lines.push(format!("{}{}╰{}╯{}", bg(BG_MODAL), fg(BORDER_ACTIVE), "─".repeat(box_w - 2), RESET));

        let top_r = total_h.saturating_sub(box_lines.len()) / 2;
        let left_c = total_w.saturating_sub(box_w) / 2;
        for (i, bl) in box_lines.into_iter().enumerate() {
            let r = top_r + i;
            if r < rows.len() {
                rows[r].push_str(&format!("\x1b[{};{}H{}", r + 1, left_c + 1, bl));
            }
        }
        rows
    }

    fn parse_input_events(data: &[u8]) -> Vec<InputEvent> {
        let mut events = Vec::new();
        let mut i = 0;
        let n = data.len();
        while i < n {
            let b = data[i];
            if b == 0x1b {
                if i + 1 == n {
                    events.push(InputEvent::Key("ESC".into()));
                    i += 1;
                    continue;
                }
                if data[i..].starts_with(b"\x1b[<") {
                    let mut j = i + 3;
                    while j < n && data[j] != b'M' && data[j] != b'm' && j - i < 32 {
                        j += 1;
                    }
                    if j < n && (data[j] == b'M' || data[j] == b'm') {
                        let kind = data[j] as char;
                        if let Ok(s) = std::str::from_utf8(&data[i + 3..j]) {
                            let parts: Vec<&str> = s.split(';').collect();
                            if parts.len() == 3 {
                                if let (Ok(btn), Ok(col), Ok(row)) = (
                                    parts[0].parse::<u32>(),
                                    parts[1].parse::<usize>(),
                                    parts[2].parse::<usize>(),
                                ) {
                                    events.push(InputEvent::Mouse(btn, col, row, kind));
                                    i = j + 1;
                                    continue;
                                }
                            }
                        }
                    }
                }
                let seqs: &[(&[u8], &str)] = &[
                    (b"\x1b[A", "UP"),
                    (b"\x1b[B", "DOWN"),
                    (b"\x1b[C", "RIGHT"),
                    (b"\x1b[D", "LEFT"),
                ];
                let mut matched = false;
                for &(sq, nm) in seqs {
                    if data[i..].starts_with(sq) {
                        events.push(InputEvent::Key(nm.into()));
                        i += sq.len();
                        matched = true;
                        break;
                    }
                }
                if matched {
                    continue;
                }
                i += 1;
                continue;
            }
            match b {
                0x0d | 0x0a => { events.push(InputEvent::Key("ENTER".into())); i += 1; }
                0x7f | 0x08 => { events.push(InputEvent::Key("BACKSPACE".into())); i += 1; }
                0x09 => { events.push(InputEvent::Key("TAB".into())); i += 1; }
                0x03 => { events.push(InputEvent::Key("CTRL_C".into())); i += 1; }
                0x20 => { events.push(InputEvent::Key("SPACE".into())); i += 1; }
                0..=0x7f => { events.push(InputEvent::Key((b as char).to_string())); i += 1; }
                _ => {
                    let ln = if (b & 0xe0) == 0xc0 { 2 } else if (b & 0xf0) == 0xe0 { 3 } else if (b & 0xf8) == 0xf0 { 4 } else { i += 1; continue; };
                    if i + ln <= n {
                        if let Ok(s) = std::str::from_utf8(&data[i..i + ln]) {
                            events.push(InputEvent::Key(s.to_string()));
                        }
                        i += ln;
                    } else {
                        break;
                    }
                }
            }
        }
        events
    }

    pub fn run(&mut self) {
        let fd = libc::STDIN_FILENO;
        let old = set_raw_mode(fd);
        self.orig_termios = old;
        let resized = Arc::new(AtomicBool::new(false));
        let _ = signal_hook::flag::register(signal_hook::consts::SIGWINCH, Arc::clone(&resized));

        let mut stdout = io::stdout();
        let _ = write!(stdout, "\x1b[?1049h\x1b[?25l\x1b[?1000h\x1b[?1006h");
        let _ = stdout.flush();

        let mut buf = [0u8; 4096];
        let mut wake_buf = [0u8; 128];
        while self.running {
            self.drain_bg();
            if resized.swap(false, Ordering::Relaxed) {
                self.dirty = true;
            }
            if !self.status_msg.is_empty() && self.status_until.map(|u| Instant::now() >= u).unwrap_or(true) {
                self.status_msg.clear();
                self.dirty = true;
            }
            if self.dirty {
                let (w, h) = get_terminal_size();
                let frame = self.render_frame_to_str(w, h);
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
            let mut tv = libc::timeval { tv_sec: 0, tv_usec: 150_000 };
            let rc = unsafe { libc::select(nfds, &mut rfds, std::ptr::null_mut(), std::ptr::null_mut(), &mut tv) };
            if rc < 0 {
                if io::Error::last_os_error().raw_os_error() == Some(libc::EINTR) {
                    continue;
                }
                break;
            }
            if self.wake_r >= 0 && unsafe { libc::FD_ISSET(self.wake_r, &rfds) } {
                unsafe { libc::read(self.wake_r, wake_buf.as_mut_ptr() as *mut libc::c_void, wake_buf.len()); }
            }
            if unsafe { libc::FD_ISSET(fd, &rfds) } {
                let n = unsafe { libc::read(fd, buf.as_mut_ptr() as *mut libc::c_void, buf.len()) };
                if n <= 0 {
                    break;
                }
                for ev in Self::parse_input_events(&buf[..n as usize]) {
                    match ev {
                        InputEvent::Key(k) => self.handle_key(&k),
                        InputEvent::Mouse(b, c, r, kind) => self.handle_mouse(b, c, r, kind),
                    }
                    if !self.running {
                        break;
                    }
                }
            }
        }
        let _ = write!(stdout, "\x1b[?1006l\x1b[?1000l\x1b[?25h\x1b[?1049l");
        let _ = stdout.flush();
        if let Some(o) = old {
            restore_term(fd, &o);
        }
        if self.wake_r >= 0 {
            unsafe { libc::close(self.wake_r); }
        }
        if self.wake_w >= 0 {
            unsafe { libc::close(self.wake_w); }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_headless_render_notebook_tui() {
        let mut app = SequoiaNotebook::new(None, true);
        let frame = app.render_frame_to_str(136, 38);
        assert!(frame.contains("Sequoia NotebookLM"));
        assert!(frame.contains("CUADERNOS"));
        assert!(frame.contains("INSPECTOR"));
    }
}
