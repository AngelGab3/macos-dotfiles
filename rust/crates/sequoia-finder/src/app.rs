use crate::drive_ops::{
    detect_drive_remote, download_drive_entry, format_drive_mod_time, friendly_mime_label,
    icon_for_drive_entry, is_colab_entry, list_drive_dir, open_drive_folder_web,
    open_drive_in_browser, rclone_bin, trash_drive_entry, upload_local_to_drive, DriveCache,
    DriveEntry, DriveStatus,
};
use crate::git_ops::{
    commit_and_push, find_enclosing_repo, inspect_repo, is_git_repo_dir, pull_repo, GitCache,
    GitInfo,
};
use crate::macos_ops::{
    compress_or_extract, copy_dir_recursive, copy_files_to_macos_clipboard, create_symlink,
    duplicate_items, get_item_info, is_archive, list_open_with_apps, list_printers,
    open_in_preview_for_print, open_with_app, print_files, read_finder_tags, share_airdrop,
    share_menu, toggle_finder_tag, write_finder_tags, OpenWithApp, PrinterInfo,
};
use crate::preview::{
    build_dir_preview, compile_latex, get_pdf_page_count, in_kitty, is_audio_ext, is_img_ext,
    is_md_ext, is_pdf_ext, is_pdf_stale, is_tex_ext, kitty_clear_seq, kitty_place_seq,
    read_audio_preview, read_text_preview, render_image_png, render_markdown_preview,
    render_pdf_page, sibling_pdf, KittyBox, LatexResult,
};
use crate::python_ops::{
    clean_python_caches, compute_env_size, create_conda_env, create_uv_venv,
    detect_project_python_badge, discover_python_envs, install_package_in_env, list_env_packages,
    open_kitty_with_env, remove_python_env, PyEnvInfo, PyEnvKind,
};
use crate::theme::{
    bg, display_width, fg, format_mtime, format_size, icon_for_entry, pad_vis, pad_vis_align,
    tag_color_by_index, truncate_vis, ACCENT_AHEAD, ACCENT_CLEAN, ACCENT_DIRTY, ACCENT_ERR,
    BG_CARD, BG_CARD_ALT, BG_HEADER, BG_MODAL, BG_SELECTED, BOLD, BORDER_ACTIVE, BORDER_SUBTLE,
    DEFAULT_BG, FG_FAINT, FG_MUTED, FG_PRIMARY, FG_SECONDARY, FINDER_TAGS, RESET,
};
use sequoia_core::config::{home_dir, scripts_bin_dir, shorten_home};
use sequoia_core::macos::{enriched_path, resolve_bin, run_command_timeout};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::{self, Write};
use std::os::fd::RawFd;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

#[derive(Debug, Clone)]
pub struct DirEntry {
    pub path: PathBuf,
    pub name: String,
    pub is_dir: bool,
    pub size: u64,
    pub mtime: f64,
    #[allow(dead_code)]
    pub is_symlink: bool,
    pub is_git: bool,
    pub has_tex: bool,
    pub py_badge: Option<String>,
    pub item_count: i32, // -1 if unknown/unreadable
    pub tags: Vec<(String, i32)>,
}

impl DirEntry {
    pub fn ext(&self) -> String {
        if self.is_dir {
            return String::new();
        }
        self.path
            .extension()
            .map(|s| format!(".{}", s.to_string_lossy().to_lowercase()))
            .unwrap_or_default()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SidebarTarget {
    Local(PathBuf),
    Drive,
    NotebookLM,
    PythonEnvs,
}

#[derive(Debug, Clone)]
pub struct SidebarItem {
    pub label: String,
    pub target: SidebarTarget,
    pub section: &'static str,
    pub icon: &'static str,
    pub shortcut: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum ActiveSpace {
    Local,
    Drive,
    PythonEnvs,
}

#[derive(Debug, Clone)]
struct ClickRegion {
    row: usize,
    col_start: usize,
    col_end: usize,
    row_end: usize,
    kind: &'static str,
    index: usize,
}

#[derive(Debug, Clone, Default)]
struct PreviewState {
    key: String,
    lines: Vec<String>,
    image_path: Option<PathBuf>,
    pdf_page: usize,
    pdf_pages: usize,
    is_pdf: bool,
    #[allow(dead_code)]
    is_tex: bool,
    #[allow(dead_code)]
    is_binary: bool,
    #[allow(dead_code)]
    loading: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum ModalKind {
    GitPush,
    New,
    Rename,
    Trash,
    Help,
    Actions,
    OpenWith,
    Print,
    Tags,
    Info,
    PyCreate,
    PyInstall,
    PyRemoveConfirm,
    DriveTrashConfirm,
}

#[derive(Debug, Clone)]
struct ModalState {
    kind: ModalKind,
    title: String,
    input_text: String,
    cursor: usize, // char index
    repo_path: Option<PathBuf>,
    git_info: Option<GitInfo>,
    targets: Vec<PathBuf>,
    prompt_only: bool,
    menu_items: Vec<(String, String, String)>, // (key_hint, label, action_id)
    menu_idx: usize,
    info_rows: Vec<(String, String)>,
    loading: bool,
}

enum BgEvent {
    Redraw,
    PreviewReady(PreviewState),
    LatexDone(PathBuf, LatexResult),
    GitPushModalReady(PathBuf, Option<GitInfo>),
    GitOpDone(PathBuf, bool, String),
    ZipDone(bool, String, Option<PathBuf>),
    OpenWithReady(PathBuf, Vec<OpenWithApp>),
    PrintersReady(Vec<PathBuf>, Vec<PrinterInfo>),
    PrintDone(bool, String),
    InfoReady(PathBuf, Vec<(String, String)>),
    DriveLoaded(String, DriveStatus),
    DriveActionDone(bool, String, bool),
    PyEnvsLoaded(Vec<PyEnvInfo>),
    PyEnvSizeReady(PathBuf, u64),
    PyEnvPackagesReady(PathBuf, Vec<(String, String)>),
    PyOpDone(bool, String, bool),
}

#[derive(Debug, Clone)]
enum InputEvent {
    Key(String),
    Mouse(u32, usize, usize, char),
}

const SORT_MODES: [&str; 4] = ["name", "mtime", "size", "type"];

fn sort_label(mode: &str) -> &'static str {
    match mode {
        "mtime" => "Fecha",
        "size" => "Tamaño",
        "type" => "Tipo",
        _ => "Nombre",
    }
}

fn quick_scan_dir_meta(path: &Path) -> (bool, bool, i32) {
    let is_git = is_git_repo_dir(path);
    let mut has_tex = false;
    let mut count = 0i32;
    let Ok(rd) = fs::read_dir(path) else {
        return (is_git, false, -1);
    };
    for de in rd.flatten() {
        let name = de.file_name();
        let s = name.to_string_lossy();
        if s.starts_with('.') {
            continue;
        }
        count += 1;
        if !has_tex {
            let low = s.to_lowercase();
            if low.ends_with(".tex") || low.ends_with(".ltx") {
                has_tex = true;
            }
        }
        if count >= 500 {
            break;
        }
    }
    (is_git, has_tex, count)
}

fn list_directory(
    path: &Path,
    show_hidden: bool,
    sort_mode: &str,
    filter_query: &str,
) -> Vec<DirEntry> {
    let mut entries = Vec::new();
    let q = filter_query.trim().to_lowercase();
    let Ok(rd) = fs::read_dir(path) else {
        return entries;
    };
    for de in rd.flatten() {
        let name = de.file_name().to_string_lossy().into_owned();
        if !show_hidden && name.starts_with('.') {
            continue;
        }
        if !q.is_empty() && !name.to_lowercase().contains(&q) {
            continue;
        }
        let p = de.path();
        let is_sym = fs::symlink_metadata(&p)
            .map(|m| m.file_type().is_symlink())
            .unwrap_or(false);
        let (is_d, sz, mt) = match fs::metadata(&p) {
            Ok(m) => {
                let d = m.is_dir();
                (
                    d,
                    if d { 0 } else { m.len() },
                    m.mtime() as f64 + (m.mtime_nsec() as f64) * 1e-9,
                )
            }
            Err(_) => (false, 0, 0.0),
        };
        let (is_g, has_t, cnt) = if is_d {
            quick_scan_dir_meta(&p)
        } else {
            (false, false, 0)
        };
        let py_badge = if is_d {
            detect_project_python_badge(&p)
        } else {
            None
        };
        entries.push(DirEntry {
            tags: read_finder_tags(&p),
            path: p,
            name,
            is_dir: is_d,
            size: sz,
            mtime: mt,
            is_symlink: is_sym,
            is_git: is_g,
            has_tex: has_t,
            py_badge,
            item_count: cnt,
        });
    }

    match sort_mode {
        "mtime" => entries.sort_by(|a, b| {
            (!a.is_dir)
                .cmp(&(!b.is_dir))
                .then_with(|| {
                    b.mtime
                        .partial_cmp(&a.mtime)
                        .unwrap_or(std::cmp::Ordering::Equal)
                })
                .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
        }),
        "size" => entries.sort_by(|a, b| {
            (!a.is_dir)
                .cmp(&(!b.is_dir))
                .then_with(|| b.size.cmp(&a.size))
                .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
        }),
        "type" => entries.sort_by(|a, b| {
            (!a.is_dir)
                .cmp(&(!b.is_dir))
                .then_with(|| a.ext().cmp(&b.ext()))
                .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
        }),
        _ => entries.sort_by(|a, b| {
            (!a.is_dir)
                .cmp(&(!b.is_dir))
                .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
        }),
    }
    entries
}

fn build_sidebar_items() -> Vec<SidebarItem> {
    let home = home_dir();
    let mut items = Vec::new();
    let mut seen = HashSet::new();

    let mut add = |items: &mut Vec<SidebarItem>,
                   label: String,
                   path: PathBuf,
                   section: &'static str,
                   icon: &'static str|
     -> bool {
        if !path.is_dir() {
            return false;
        }
        let key = fs::canonicalize(&path)
            .unwrap_or_else(|_| path.clone())
            .to_string_lossy()
            .into_owned();
        if seen.insert(key) {
            items.push(SidebarItem {
                label,
                target: SidebarTarget::Local(path),
                section,
                icon,
                shortcut: 0,
            });
            true
        } else {
            false
        }
    };

    add(&mut items, "Inicio".into(), home.clone(), "Favoritos", "\u{f015}");
    add(&mut items, "Desktop".into(), home.join("Desktop"), "Favoritos", "\u{f108}");
    add(
        &mut items,
        "Documents".into(),
        home.join("Documents"),
        "Favoritos",
        "\u{f07c}",
    );
    add(
        &mut items,
        "Downloads".into(),
        home.join("Downloads"),
        "Favoritos",
        "\u{f019}",
    );
    add(
        &mut items,
        "Music".into(),
        home.join("Music"),
        "Favoritos",
        "\u{f001}",
    );
    add(
        &mut items,
        "Linux".into(),
        home.join("Documents").join("Linux"),
        "Favoritos",
        "\u{f17c}",
    );
    let geom = if home.join("Documents").join("Geometry_and_Physics").is_dir() {
        home.join("Documents").join("Geometry_and_Physics")
    } else {
        home.join("Documents").join("Geometry_and_Physics ")
    };
    add(&mut items, "Geometry".into(), geom, "Favoritos", "\u{f1ec}");

    // Espacios: Kandly, Drive, NotebookLM, Python
    let kandly_vault = home.join("Documents").join("My_notes").join("vault");
    add(&mut items, "Kandly".into(), kandly_vault, "Espacios", "\u{f02d}");
    items.push(SidebarItem {
        label: "Drive".into(),
        target: SidebarTarget::Drive,
        section: "Espacios",
        icon: "\u{f0c2}",
        shortcut: 0,
    });
    items.push(SidebarItem {
        label: "NotebookLM".into(),
        target: SidebarTarget::NotebookLM,
        section: "Espacios",
        icon: "\u{f0eb}",
        shortcut: 0,
    });
    items.push(SidebarItem {
        label: "Python".into(),
        target: SidebarTarget::PythonEnvs,
        section: "Espacios",
        icon: "\u{e73c}",
        shortcut: 0,
    });

    let zoxide = resolve_bin("zoxide", &["/opt/homebrew/bin/zoxide"]);
    let mut zcmd = Command::new(zoxide);
    zcmd.args(["query", "-l"]);
    if let Ok(proc) = run_command_timeout(&mut zcmd, Duration::from_secs(2)) {
        if proc.status.success() {
            let txt = String::from_utf8_lossy(&proc.stdout);
            let mut added = 0;
            for ln in txt.lines() {
                let p = PathBuf::from(ln.trim());
                let Some(nm) = p.file_name().and_then(|s| s.to_str()) else {
                    continue;
                };
                if nm.is_empty() || nm.starts_with('.') {
                    continue;
                }
                if add(&mut items, nm.to_string(), p, "Recientes", "\u{f07b}") {
                    added += 1;
                }
                if added >= 5 {
                    break;
                }
            }
        }
    }

    for (idx, it) in items.iter_mut().take(9).enumerate() {
        it.shortcut = idx + 1;
    }
    items
}

fn get_terminal_size() -> (usize, usize) {
    let mut ws: libc::winsize = unsafe { std::mem::zeroed() };
    let rc = unsafe { libc::ioctl(libc::STDOUT_FILENO, libc::TIOCGWINSZ, &mut ws) };
    if rc == 0 && ws.ws_col > 0 && ws.ws_row > 0 {
        (ws.ws_col as usize, ws.ws_row as usize)
    } else {
        (120, 34)
    }
}

fn get_cell_pixel_size() -> (f64, f64) {
    let mut ws: libc::winsize = unsafe { std::mem::zeroed() };
    let rc = unsafe { libc::ioctl(libc::STDOUT_FILENO, libc::TIOCGWINSZ, &mut ws) };
    if rc == 0 && ws.ws_xpixel > 0 && ws.ws_ypixel > 0 && ws.ws_col > 0 && ws.ws_row > 0 {
        (
            ws.ws_xpixel as f64 / ws.ws_col as f64,
            ws.ws_ypixel as f64 / ws.ws_row as f64,
        )
    } else {
        (18.0, 38.0)
    }
}

fn unique_dest(dest: &Path) -> PathBuf {
    if !dest.exists() {
        return dest.to_path_buf();
    }
    let parent = dest.parent().unwrap_or_else(|| Path::new("."));
    let is_dir = dest.is_dir();
    let (stem, suffix) = if is_dir {
        (
            dest.file_name()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default(),
            String::new(),
        )
    } else {
        (
            dest.file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default(),
            dest.extension()
                .map(|s| format!(".{}", s.to_string_lossy()))
                .unwrap_or_default(),
        )
    };
    for i in 1..100 {
        let tag = if i == 1 {
            String::new()
        } else {
            i.to_string()
        };
        let cand = parent.join(format!("{}_copia{}{}", stem, tag, suffix));
        if !cand.exists() {
            return cand;
        }
    }
    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    parent.join(format!("{}_{}{}", stem, ts, suffix))
}

fn shlex_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

fn set_raw_mode(fd: RawFd) -> Option<libc::termios> {
    let mut old: libc::termios = unsafe { std::mem::zeroed() };
    if unsafe { libc::tcgetattr(fd, &mut old) } != 0 {
        return None;
    }
    let mut raw = old;
    unsafe { libc::cfmakeraw(&mut raw) };
    if unsafe { libc::tcsetattr(fd, libc::TCSADRAIN, &raw) } != 0 {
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

fn char_to_byte_idx(s: &str, char_idx: usize) -> usize {
    s.char_indices()
        .nth(char_idx)
        .map(|(b, _)| b)
        .unwrap_or(s.len())
}

pub struct SequoiaFinder {
    pub cwd: PathBuf,
    cwd_file: Option<PathBuf>,
    headless: bool,

    view_mode: &'static str, // "cards" | "columns"
    show_sidebar: bool,
    show_preview: bool,
    show_hidden: bool,
    sort_mode: &'static str,
    filter_query: String,
    filter_active: bool,

    sidebar: Vec<SidebarItem>,
    entries: Vec<DirEntry>,
    parent_entries: Vec<DirEntry>,
    selected_idx: usize,
    scroll_row: usize,
    parent_scroll: usize,
    selected_paths: HashSet<PathBuf>,

    clipboard_paths: Vec<PathBuf>,
    clipboard_cut: bool,

    pdf_page: usize,
    tex_preview_mode: &'static str, // "pdf" | "source"
    md_preview_mode: &'static str,  // "render" | "source"
    preview_scroll: usize,
    last_preview_w: usize,
    last_preview_rows: usize,
    watch_tex_path: Option<PathBuf>,
    watch_mtime_ns: i64,
    last_latex_results: HashMap<PathBuf, LatexResult>,
    compiling_tex: HashSet<PathBuf>,
    last_preview_poll: Instant,

    preview: PreviewState,
    modal: Option<ModalState>,
    status_msg: String,
    status_color: &'static str,
    status_until: Option<Instant>,
    busy_msg: String,

    running: bool,
    dirty_render: bool,
    kitty_has_image: bool,
    last_image_box: Option<(usize, usize, usize, usize, PathBuf)>,
    click_regions: Vec<ClickRegion>,
    last_click: (Instant, &'static str, usize),
    grid_cols: usize,
    last_preview_key: String,

    wake_r: RawFd,
    wake_w: RawFd,
    orig_termios: Option<libc::termios>,
    tx: Sender<BgEvent>,
    rx: Receiver<BgEvent>,
    git_cache: GitCache,

    active_space: ActiveSpace,
    drive_remote: Option<String>,
    drive_path: String,
    drive_entries: Vec<DriveEntry>,
    drive_selected_idx: usize,
    drive_scroll: usize,
    drive_cache: DriveCache,
    drive_status_note: Option<String>,
    drive_loading: bool,
    drive_folder_ids: HashMap<String, String>,
    pending_drive_trash: Option<DriveEntry>,

    py_envs: Vec<PyEnvInfo>,
    py_selected_idx: usize,
    py_scroll: usize,
    py_loading: bool,
    py_packages_cache: HashMap<PathBuf, Vec<(String, String)>>,
    py_sizes_requested: HashSet<PathBuf>,
    py_packages_requested: HashSet<PathBuf>,
}

impl SequoiaFinder {
    pub fn new(start_path: PathBuf, cwd_file: Option<PathBuf>, headless: bool) -> Self {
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
        let tx_git = tx.clone();
        let git_cache = GitCache::new(Arc::new(move || {
            let _ = tx_git.send(BgEvent::Redraw);
            wake_pipe(wake_w);
        }));

        let mut app = Self {
            cwd: start_path,
            cwd_file,
            headless,
            view_mode: "cards",
            show_sidebar: true,
            show_preview: true,
            show_hidden: false,
            sort_mode: "name",
            filter_query: String::new(),
            filter_active: false,
            sidebar: build_sidebar_items(),
            entries: Vec::new(),
            parent_entries: Vec::new(),
            selected_idx: 0,
            scroll_row: 0,
            parent_scroll: 0,
            selected_paths: HashSet::new(),
            clipboard_paths: Vec::new(),
            clipboard_cut: false,
            pdf_page: 1,
            tex_preview_mode: "pdf",
            md_preview_mode: "render",
            preview_scroll: 0,
            last_preview_w: 56,
            last_preview_rows: 24,
            watch_tex_path: None,
            watch_mtime_ns: 0,
            last_latex_results: HashMap::new(),
            compiling_tex: HashSet::new(),
            last_preview_poll: Instant::now(),
            preview: PreviewState {
                pdf_page: 1,
                pdf_pages: 1,
                ..Default::default()
            },
            modal: None,
            status_msg: String::new(),
            status_color: FG_MUTED,
            status_until: None,
            busy_msg: String::new(),
            running: true,
            dirty_render: true,
            kitty_has_image: false,
            last_image_box: None,
            click_regions: Vec::new(),
            last_click: (Instant::now() - Duration::from_secs(10), "", usize::MAX),
            grid_cols: 1,
            last_preview_key: String::new(),
            wake_r,
            wake_w,
            orig_termios: None,
            tx,
            rx,
            git_cache,
            active_space: ActiveSpace::Local,
            drive_remote: None,
            drive_path: String::new(),
            drive_entries: Vec::new(),
            drive_selected_idx: 0,
            drive_scroll: 0,
            drive_cache: DriveCache::new(),
            drive_status_note: None,
            drive_loading: false,
            drive_folder_ids: HashMap::new(),
            pending_drive_trash: None,
            py_envs: Vec::new(),
            py_selected_idx: 0,
            py_scroll: 0,
            py_loading: false,
            py_packages_cache: HashMap::new(),
            py_sizes_requested: HashSet::new(),
            py_packages_requested: HashSet::new(),
        };
        app.reload_dir(None);
        app
    }

    fn set_status(&mut self, msg: impl Into<String>, color: &'static str, duration_secs: f64) {
        self.status_msg = msg.into();
        self.status_color = color;
        self.status_until = Some(Instant::now() + Duration::from_secs_f64(duration_secs));
        self.dirty_render = true;
    }

    fn reload_dir(&mut self, keep_selection: Option<&Path>) {
        self.entries = list_directory(
            &self.cwd,
            self.show_hidden,
            self.sort_mode,
            &self.filter_query,
        );
        if let Some(parent) = self.cwd.parent().filter(|p| *p != self.cwd) {
            self.parent_entries = list_directory(parent, self.show_hidden, "name", "");
        } else {
            self.parent_entries.clear();
        }

        if let Some(target) = keep_selection {
            if let Some(pos) = self.entries.iter().position(|e| e.path == target) {
                self.selected_idx = pos;
            } else {
                self.selected_idx = self.selected_idx.min(self.entries.len().saturating_sub(1));
            }
        } else {
            self.selected_idx = self.selected_idx.min(self.entries.len().saturating_sub(1));
        }

        self.pdf_page = 1;
        self.preview_scroll = 0;
        self.last_preview_key.clear();
        if let Some(enc) = find_enclosing_repo(&self.cwd) {
            self.git_cache.get(&enc, false);
        }
        for e in self.entries.iter().take(40) {
            if e.is_dir && e.is_git {
                self.git_cache.get(&e.path, false);
            }
        }
        self.schedule_preview();
        self.dirty_render = true;
    }

    fn navigate_to(&mut self, path: &Path, select_path: Option<&Path>) {
        let Ok(target) = fs::canonicalize(path) else {
            let nm = path
                .file_name()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default();
            self.set_status(format!("No se puede abrir: {}", nm), ACCENT_ERR, 4.0);
            return;
        };
        if !target.is_dir() {
            return;
        }
        self.active_space = ActiveSpace::Local;
        self.cwd = target;
        self.filter_query.clear();
        self.filter_active = false;
        self.selected_idx = 0;
        self.scroll_row = 0;
        self.reload_dir(select_path);
    }

    fn activate_sidebar_target(&mut self, target: SidebarTarget) {
        match target {
            SidebarTarget::Local(p) => self.navigate_to(&p, None),
            SidebarTarget::Drive => self.enter_drive_space(false),
            SidebarTarget::NotebookLM => self.launch_notebooklm(None),
            SidebarTarget::PythonEnvs => self.enter_python_space(false),
        }
    }

    fn launch_notebooklm(&mut self, add_source: Option<&Path>) {
        let bin = scripts_bin_dir().join("sequoia-notebook");
        if !bin.is_file() {
            self.set_status("sequoia-notebook aún no está compilado", ACCENT_DIRTY, 4.0);
            return;
        }
        let bin_s = bin.to_string_lossy().into_owned();
        if let Some(src) = add_source {
            let src_s = src.to_string_lossy().into_owned();
            self.run_external_tui(&bin_s, &["--add-source", &src_s], Some(&self.cwd.clone()));
        } else {
            self.run_external_tui(&bin_s, &[], Some(&self.cwd.clone()));
        }
        self.dirty_render = true;
    }

    // ── Google Drive (rclone lsjson, 0 RAM en reposo, 0 descargas) ──────────
    fn enter_drive_space(&mut self, force_refresh: bool) {
        self.active_space = ActiveSpace::Drive;
        self.filter_query.clear();
        self.filter_active = false;
        self.kitty_has_image = false;
        self.last_image_box = None;
        if force_refresh {
            self.drive_cache.invalidate(&self.drive_path);
            self.drive_remote = None;
        }
        self.load_drive_dir(&self.drive_path.clone(), force_refresh);
    }

    fn load_drive_dir(&mut self, rel_path: &str, force: bool) {
        let clean = rel_path.trim_matches('/').to_string();
        self.drive_path = clean.clone();
        self.drive_selected_idx = 0;
        self.drive_scroll = 0;
        if !force {
            if let Some(cached) = self.drive_cache.get(&clean) {
                self.drive_entries = cached.clone();
                self.drive_status_note = None;
                self.drive_loading = false;
                self.dirty_render = true;
                return;
            }
        }
        self.drive_loading = true;
        self.drive_status_note = None;
        self.busy_msg = if clean.is_empty() {
            "Consultando Google Drive…".into()
        } else {
            format!("Consultando Drive/{}…", clean)
        };
        self.dirty_render = true;

        if self.headless {
            self.drive_loading = false;
            self.busy_msg.clear();
            return;
        }

        let tx = self.tx.clone();
        let wake_w = self.wake_w;
        let cached_remote = self.drive_remote.clone();
        thread::spawn(move || {
            let status = if let Some(rem) = cached_remote.or_else(detect_drive_remote) {
                let res = list_drive_dir(&rem, &clean);
                match res {
                    DriveStatus::Ready(v) => DriveStatus::Ready(v),
                    other => other,
                }
            } else if !crate::drive_ops::is_rclone_installed() {
                DriveStatus::NotInstalled
            } else {
                DriveStatus::NotConfigured
            };
            let _ = tx.send(BgEvent::DriveLoaded(clean, status));
            wake_pipe(wake_w);
        });
    }

    fn filtered_drive_entries(&self) -> Vec<&DriveEntry> {
        let q = self.filter_query.trim().to_lowercase();
        if q.is_empty() {
            return self.drive_entries.iter().collect();
        }
        self.drive_entries
            .iter()
            .filter(|e| e.name.to_lowercase().contains(&q))
            .collect()
    }

    fn current_drive_entry(&self) -> Option<DriveEntry> {
        self.filtered_drive_entries()
            .get(self.drive_selected_idx)
            .cloned()
            .cloned()
    }

    fn open_drive_entry(&mut self, entry: DriveEntry) {
        if entry.is_dir {
            let next_path = if self.drive_path.is_empty() {
                entry.name.clone()
            } else {
                format!("{}/{}", self.drive_path.trim_matches('/'), entry.name)
            };
            if !entry.id.is_empty() {
                self.drive_folder_ids.insert(next_path.clone(), entry.id);
            }
            self.filter_query.clear();
            self.filter_active = false;
            self.load_drive_dir(&next_path, false);
        } else {
            let (ok, msg) = open_drive_in_browser(&entry);
            self.set_status(msg, if ok { ACCENT_AHEAD } else { ACCENT_ERR }, 3.5);
        }
    }

    fn drive_go_up(&mut self) {
        let clean = self.drive_path.trim_matches('/');
        if clean.is_empty() {
            return;
        }
        let parent = clean
            .rsplit_once('/')
            .map(|(p, _)| p.to_string())
            .unwrap_or_default();
        self.filter_query.clear();
        self.filter_active = false;
        self.load_drive_dir(&parent, false);
    }

    fn download_selected_drive_entry(&mut self) {
        let Some(entry) = self.current_drive_entry() else {
            return;
        };
        let Some(rem) = self.drive_remote.clone().or_else(detect_drive_remote) else {
            self.set_status("Configura rclone primero (pulsa L)", ACCENT_DIRTY, 4.0);
            return;
        };
        self.busy_msg = format!("Descargando {}…", entry.name);
        self.dirty_render = true;
        let dest = home_dir().join("Downloads");
        let tx = self.tx.clone();
        let wake_w = self.wake_w;
        thread::spawn(move || {
            let (ok, msg) = download_drive_entry(&rem, &entry, &dest);
            let _ = tx.send(BgEvent::DriveActionDone(ok, msg, false));
            wake_pipe(wake_w);
        });
    }

    fn upload_local_entry_to_drive(&mut self, local_path: PathBuf) {
        let Some(rem) = self.drive_remote.clone().or_else(detect_drive_remote) else {
            self.set_status("Google Drive no configurado (ve a Drive → L)", ACCENT_DIRTY, 4.5);
            return;
        };
        let nm = local_path
            .file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        self.busy_msg = format!("Subiendo {} a Drive…", nm);
        self.dirty_render = true;
        let dest_rel = self.drive_path.clone();
        let tx = self.tx.clone();
        let wake_w = self.wake_w;
        thread::spawn(move || {
            let (ok, msg) = upload_local_to_drive(&rem, &local_path, &dest_rel);
            let _ = tx.send(BgEvent::DriveActionDone(ok, msg, true));
            wake_pipe(wake_w);
        });
    }

    // ── Python environments (lazy discovery, uv / conda / .venv) ────────────
    fn enter_python_space(&mut self, force_refresh: bool) {
        self.active_space = ActiveSpace::PythonEnvs;
        self.filter_query.clear();
        self.filter_active = false;
        self.kitty_has_image = false;
        self.last_image_box = None;
        if !force_refresh && !self.py_envs.is_empty() {
            self.request_selected_py_details();
            self.dirty_render = true;
            return;
        }
        self.py_loading = true;
        self.py_sizes_requested.clear();
        self.py_packages_requested.clear();
        if force_refresh {
            self.py_packages_cache.clear();
        }
        self.busy_msg = "Buscando entornos Python (conda / uv / .venv)…".into();
        self.dirty_render = true;
        if self.headless {
            self.py_loading = false;
            self.busy_msg.clear();
            return;
        }
        let tx = self.tx.clone();
        let wake_w = self.wake_w;
        thread::spawn(move || {
            let envs = discover_python_envs();
            let _ = tx.send(BgEvent::PyEnvsLoaded(envs));
            wake_pipe(wake_w);
        });
    }

    fn filtered_py_envs(&self) -> Vec<&PyEnvInfo> {
        let q = self.filter_query.trim().to_lowercase();
        if q.is_empty() {
            return self.py_envs.iter().collect();
        }
        self.py_envs
            .iter()
            .filter(|e| {
                e.name.to_lowercase().contains(&q)
                    || e.kind.badge().to_lowercase().contains(&q)
                    || e.python_version.to_lowercase().contains(&q)
            })
            .collect()
    }

    fn current_py_env(&self) -> Option<PyEnvInfo> {
        self.filtered_py_envs()
            .get(self.py_selected_idx)
            .cloned()
            .cloned()
    }

    fn request_selected_py_details(&mut self) {
        let Some(env) = self.current_py_env() else {
            return;
        };
        if env.size_bytes.is_none() && self.py_sizes_requested.insert(env.path.clone()) {
            let p = env.path.clone();
            let tx = self.tx.clone();
            let wake_w = self.wake_w;
            thread::spawn(move || {
                let sz = compute_env_size(&p);
                let _ = tx.send(BgEvent::PyEnvSizeReady(p, sz));
                wake_pipe(wake_w);
            });
        }
        if !self.py_packages_cache.contains_key(&env.path)
            && self.py_packages_requested.insert(env.path.clone())
        {
            let env_c = env.clone();
            let tx = self.tx.clone();
            let wake_w = self.wake_w;
            thread::spawn(move || {
                let pkgs = list_env_packages(&env_c);
                let _ = tx.send(BgEvent::PyEnvPackagesReady(env_c.path, pkgs));
                wake_pipe(wake_w);
            });
        }
    }

    fn spawn_py_create(&mut self, spec: &str) {
        let raw = spec.trim();
        let cwd = self.cwd.clone();
        let tx = self.tx.clone();
        let wake_w = self.wake_w;
        if let Some(rest) = raw.strip_prefix("conda:") {
            let mut parts = rest.splitn(2, ':');
            let name = parts.next().unwrap_or("").trim().to_string();
            let ver = parts.next().unwrap_or("3.12").trim().to_string();
            if name.is_empty() {
                self.set_status("Usa conda:<nombre>:<versión>", ACCENT_DIRTY, 3.5);
                return;
            }
            self.busy_msg = format!("Creando conda env '{}'…", name);
            self.dirty_render = true;
            thread::spawn(move || {
                let (ok, msg) = create_conda_env(&name, &ver);
                let _ = tx.send(BgEvent::PyOpDone(ok, msg, true));
                wake_pipe(wake_w);
            });
        } else {
            let ver_opt = if raw.is_empty() || raw.eq_ignore_ascii_case("uv") {
                None
            } else {
                Some(raw.to_string())
            };
            self.busy_msg = format!("Creando .venv con uv en {}…", shorten_home(&cwd));
            self.dirty_render = true;
            thread::spawn(move || {
                let (ok, msg) = create_uv_venv(&cwd, ver_opt.as_deref());
                let _ = tx.send(BgEvent::PyOpDone(ok, msg, true));
                wake_pipe(wake_w);
            });
        }
    }

    fn current_entry(&self) -> Option<&DirEntry> {
        self.entries.get(self.selected_idx)
    }

    fn target_git_repo(&self) -> Option<PathBuf> {
        if let Some(e) = self.current_entry() {
            if e.is_dir && e.is_git {
                return Some(e.path.clone());
            }
        }
        find_enclosing_repo(&self.cwd)
    }

    // ── Async preview pipeline ──────────────────────────────────────────────
    fn preview_key_for(&self, entry: Option<&DirEntry>) -> String {
        let Some(entry) = entry else {
            return format!("empty|{}", self.cwd.display());
        };
        let mt = fs::metadata(&entry.path)
            .map(|m| m.mtime() * 1_000_000_000 + m.mtime_nsec())
            .unwrap_or(0);
        if entry.is_dir {
            let g_stamp = if entry.is_git {
                self.git_cache
                    .get(&entry.path, true)
                    .map(|g| g.dirty * 1000 + g.ahead * 10 + g.recent_commits.len() + 1)
                    .unwrap_or(0)
            } else {
                0
            };
            return format!(
                "dir|{}|{}|{}|{}",
                entry.path.display(),
                mt,
                g_stamp,
                self.show_hidden
            );
        }
        let ext = entry.ext();
        if is_pdf_ext(&ext) {
            return format!("pdf|{}|{}|{}", entry.path.display(), mt, self.pdf_page);
        }
        if is_tex_ext(&ext) {
            let sp = sibling_pdf(&entry.path);
            let sp_mt = fs::metadata(&sp)
                .map(|m| m.mtime() * 1_000_000_000 + m.mtime_nsec())
                .unwrap_or(0);
            let lr_tag = self
                .last_latex_results
                .get(&entry.path)
                .map(|lr| format!("{}-{:.2}-{}", lr.ok, lr.elapsed, lr.errors.len()))
                .unwrap_or_default();
            return format!(
                "tex|{}|{}|{}|{}|{}|{}",
                entry.path.display(),
                mt,
                self.tex_preview_mode,
                self.pdf_page,
                sp_mt,
                lr_tag
            );
        }
        if is_md_ext(&ext) {
            return format!(
                "md|{}|{}|{}|{}",
                entry.path.display(),
                mt,
                self.md_preview_mode,
                self.last_preview_w
            );
        }
        if is_img_ext(&ext) {
            return format!("img|{}|{}", entry.path.display(), mt);
        }
        if is_audio_ext(&ext) {
            return format!("audio|{}|{}", entry.path.display(), mt);
        }
        format!("text|{}|{}", entry.path.display(), mt)
    }

    fn schedule_preview(&mut self) {
        if self.headless {
            if let Some(e) = self.current_entry().cloned() {
                if e.is_dir {
                    let g = if e.is_git {
                        inspect_repo(&e.path, true)
                    } else {
                        None
                    };
                    self.preview = PreviewState {
                        key: "headless".into(),
                        lines: build_dir_preview(&e.path, g.as_ref(), self.show_hidden),
                        pdf_page: 1,
                        pdf_pages: 1,
                        ..Default::default()
                    };
                } else {
                    let (lines, is_bin) = if is_md_ext(&e.ext()) {
                        render_markdown_preview(&e.path, 60, 60)
                    } else {
                        read_text_preview(&e.path, 60)
                    };
                    self.preview = PreviewState {
                        key: "headless".into(),
                        lines,
                        is_binary: is_bin,
                        pdf_page: 1,
                        pdf_pages: 1,
                        ..Default::default()
                    };
                }
            }
            return;
        }
        let entry = self.current_entry().cloned();
        let key = self.preview_key_for(entry.as_ref());
        if key == self.last_preview_key {
            return;
        }
        self.last_preview_key = key.clone();

        let Some(entry) = entry else {
            self.preview = PreviewState {
                key,
                lines: vec![format!("{}(Carpeta vacía){}", fg(FG_MUTED), RESET)],
                pdf_page: 1,
                pdf_pages: 1,
                ..Default::default()
            };
            return;
        };

        if entry.is_dir {
            let g = if entry.is_git {
                self.git_cache.get(&entry.path, true)
            } else {
                None
            };
            let lines = build_dir_preview(&entry.path, g.as_ref(), self.show_hidden);
            self.preview = PreviewState {
                key,
                lines,
                pdf_page: 1,
                pdf_pages: 1,
                ..Default::default()
            };
            return;
        }

        let ext = entry.ext();
        self.preview = PreviewState {
            key: key.clone(),
            lines: vec![format!("{}Cargando vista previa…{}", fg(FG_FAINT), RESET)],
            is_pdf: is_pdf_ext(&ext),
            is_tex: is_tex_ext(&ext),
            pdf_page: self.pdf_page,
            pdf_pages: 1,
            loading: true,
            ..Default::default()
        };

        let tx = self.tx.clone();
        let wake_w = self.wake_w;
        let pdf_page = self.pdf_page;
        let tex_mode = self.tex_preview_mode;
        let md_mode = self.md_preview_mode;
        let preview_w = self.last_preview_w.max(24);
        let latex_res = self.last_latex_results.get(&entry.path).cloned();

        thread::spawn(move || {
            let mut state = PreviewState {
                key,
                is_pdf: is_pdf_ext(&ext),
                is_tex: is_tex_ext(&ext),
                pdf_page: 1,
                pdf_pages: 1,
                ..Default::default()
            };
            if is_pdf_ext(&ext) {
                let pages = get_pdf_page_count(&entry.path);
                let pg = pdf_page.clamp(1, pages.max(1));
                state.pdf_pages = pages;
                state.pdf_page = pg;
                if in_kitty() {
                    state.image_path = render_pdf_page(&entry.path, pg);
                }
                if state.image_path.is_none() {
                    state.lines = vec![
                        format!(
                            "{}PDF · {} página(s) · {}{}",
                            fg(FG_SECONDARY),
                            pages,
                            format_size(entry.size),
                            RESET
                        ),
                        String::new(),
                        format!("{}Abre en Skim con Enter o o{}", fg(FG_MUTED), RESET),
                        format!("{}Quick Look con Espacio{}", fg(FG_MUTED), RESET),
                    ];
                }
            } else if is_tex_ext(&ext) {
                let sp = sibling_pdf(&entry.path);
                let has_pdf = sp.is_file();
                if let Some(lr) = latex_res.filter(|r| !r.ok) {
                    let mut lines = vec![
                        format!(
                            "{}{}Error al compilar LaTeX ({:.1}s){}",
                            BOLD,
                            fg(ACCENT_ERR),
                            lr.elapsed,
                            RESET
                        ),
                        String::new(),
                    ];
                    let src = if !lr.errors.is_empty() {
                        &lr.errors
                    } else {
                        &lr.log_tail
                    };
                    for err in src.iter().take(24) {
                        let col = if err.starts_with('!') || err.contains(':') {
                            ACCENT_ERR
                        } else {
                            FG_SECONDARY
                        };
                        lines.push(format!("{}{}{}", fg(col), err, RESET));
                    }
                    lines.push(String::new());
                    lines.push(format!(
                        "{}e: editar en Neovim · l: recompilar · Tab: ver fuente{}",
                        fg(FG_FAINT),
                        RESET
                    ));
                    state.lines = lines;
                } else if tex_mode == "pdf" && has_pdf {
                    let pages = get_pdf_page_count(&sp);
                    let pg = pdf_page.clamp(1, pages.max(1));
                    state.pdf_pages = pages;
                    state.pdf_page = pg;
                    state.is_pdf = true;
                    if in_kitty() {
                        state.image_path = render_pdf_page(&sp, pg);
                    }
                    if state.image_path.is_none() {
                        state.lines = vec![
                            format!(
                                "{}PDF compilado · {} pág.{}",
                                fg(ACCENT_CLEAN),
                                pages,
                                RESET
                            ),
                            format!(
                                "{}Tab: ver código .tex · Enter: Neovim{}",
                                fg(FG_MUTED),
                                RESET
                            ),
                        ];
                    }
                } else {
                    let (lines, is_bin) = read_text_preview(&entry.path, 140);
                    state.lines = lines;
                    state.is_binary = is_bin;
                }
            } else if is_md_ext(&ext) {
                let (lines, is_bin) = if md_mode == "render" {
                    render_markdown_preview(&entry.path, preview_w, 600)
                } else {
                    read_text_preview(&entry.path, 300)
                };
                state.lines = lines;
                state.is_binary = is_bin;
                state.is_pdf = false;
                state.image_path = None;
            } else if is_audio_ext(&ext) {
                let (lines, cover) = read_audio_preview(&entry.path);
                state.lines = lines;
                state.image_path = cover;
            } else if is_img_ext(&ext) {
                if in_kitty() {
                    state.image_path = render_image_png(&entry.path);
                }
                if state.image_path.is_none() {
                    state.lines = vec![
                        format!(
                            "{}Imagen · {}{}",
                            fg(FG_SECONDARY),
                            format_size(entry.size),
                            RESET
                        ),
                        String::new(),
                        format!(
                            "{}Vista previa gráfica disponible en Kitty.{}",
                            fg(FG_MUTED),
                            RESET
                        ),
                        format!("{}Espacio: Quick Look · Enter: abrir{}", fg(FG_MUTED), RESET),
                    ];
                }
            } else {
                let (lines, is_bin) = read_text_preview(&entry.path, 140);
                state.is_binary = is_bin;
                if is_bin {
                    state.lines = vec![
                        format!("{}Archivo binario{}", fg(FG_MUTED), RESET),
                        String::new(),
                        format!(
                            "{}Tamaño: {}{}",
                            fg(FG_SECONDARY),
                            format_size(entry.size),
                            RESET
                        ),
                        format!(
                            "{}Modificado: {}{}",
                            fg(FG_SECONDARY),
                            format_mtime(entry.mtime),
                            RESET
                        ),
                        String::new(),
                        format!(
                            "{}Enter: abrir · Espacio: Quick Look{}",
                            fg(FG_FAINT),
                            RESET
                        ),
                    ];
                } else {
                    state.lines = lines;
                }
            }
            let _ = tx.send(BgEvent::PreviewReady(state));
            wake_pipe(wake_w);
        });
    }

    // ── LaTeX Live Compile & Watch ──────────────────────────────────────────
    fn trigger_latex_compile(&mut self, tex_path: Option<PathBuf>) {
        let tex_path = match tex_path {
            Some(p) => p,
            None => match self.current_entry() {
                Some(e) if is_tex_ext(&e.ext()) => e.path.clone(),
                _ => {
                    self.set_status(
                        "Selecciona un archivo .tex para compilar",
                        ACCENT_DIRTY,
                        4.0,
                    );
                    return;
                }
            },
        };
        if self.compiling_tex.contains(&tex_path) {
            return;
        }
        self.compiling_tex.insert(tex_path.clone());
        let name = tex_path
            .file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        self.busy_msg = format!("Compilando {}…", name);
        self.dirty_render = true;

        let tx = self.tx.clone();
        let wake_w = self.wake_w;
        thread::spawn(move || {
            let res = compile_latex(&tex_path);
            let _ = tx.send(BgEvent::LatexDone(tex_path, res));
            wake_pipe(wake_w);
        });
    }

    fn toggle_latex_watch(&mut self) {
        let entry = self.current_entry().cloned();
        if let Some(ref wp) = self.watch_tex_path {
            if entry.as_ref().map(|e| &e.path == wp).unwrap_or(true) {
                let nm = wp
                    .file_name()
                    .map(|s| s.to_string_lossy().into_owned())
                    .unwrap_or_default();
                self.watch_tex_path = None;
                self.set_status(format!("Live Watch desactivado ({})", nm), FG_MUTED, 4.0);
                return;
            }
        }
        let Some(entry) = entry.filter(|e| is_tex_ext(&e.ext())) else {
            self.set_status(
                "Selecciona un archivo .tex para Live Watch",
                ACCENT_DIRTY,
                4.0,
            );
            return;
        };
        self.watch_tex_path = Some(entry.path.clone());
        self.watch_mtime_ns = fs::metadata(&entry.path)
            .map(|m| m.mtime() * 1_000_000_000 + m.mtime_nsec())
            .unwrap_or(0);
        self.set_status(
            format!(
                "⟳ Live Watch activo: {} (auto-compila al guardar)",
                entry.name
            ),
            ACCENT_AHEAD,
            5.0,
        );
        self.trigger_latex_compile(Some(entry.path));
    }

    fn poll_latex_watch(&mut self) {
        let Some(wp) = self.watch_tex_path.clone() else {
            return;
        };
        if self.compiling_tex.contains(&wp) {
            return;
        }
        if let Ok(m) = fs::metadata(&wp) {
            let mt = m.mtime() * 1_000_000_000 + m.mtime_nsec();
            if mt > self.watch_mtime_ns {
                self.watch_mtime_ns = mt;
                self.trigger_latex_compile(Some(wp));
            }
        }
    }

    fn poll_live_preview(&mut self) {
        if self.last_preview_poll.elapsed() < Duration::from_millis(400) {
            return;
        }
        self.last_preview_poll = Instant::now();
        if !self.show_preview || self.modal.is_some() {
            return;
        }
        let Some(e) = self.current_entry().cloned() else {
            return;
        };
        if e.is_dir {
            return;
        }
        let ext = e.ext();
        if !(is_md_ext(&ext) || is_tex_ext(&ext) || is_pdf_ext(&ext)) {
            return;
        }
        if self.compiling_tex.contains(&e.path) {
            return;
        }
        if self.preview_key_for(Some(&e)) != self.last_preview_key {
            self.schedule_preview();
        }
    }

    // ── Git actions ─────────────────────────────────────────────────────────
    fn open_git_push_modal(&mut self) {
        let Some(repo) = self.target_git_repo() else {
            self.set_status(
                "La carpeta seleccionada no es un repositorio Git",
                ACCENT_DIRTY,
                4.0,
            );
            return;
        };
        let nm = repo
            .file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        self.busy_msg = format!("Consultando Git en {}…", nm);
        self.dirty_render = true;

        let tx = self.tx.clone();
        let wake_w = self.wake_w;
        thread::spawn(move || {
            let info = inspect_repo(&repo, true);
            let _ = tx.send(BgEvent::GitPushModalReady(repo, info));
            wake_pipe(wake_w);
        });
    }

    fn execute_git_push(&mut self, repo_path: PathBuf, message: String) {
        self.modal = None;
        let nm = repo_path
            .file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        self.busy_msg = format!("Subiendo cambios en {}…", nm);
        self.dirty_render = true;

        let tx = self.tx.clone();
        let wake_w = self.wake_w;
        thread::spawn(move || {
            let (ok, msg) = commit_and_push(&repo_path, &message, true);
            let _ = tx.send(BgEvent::GitOpDone(repo_path, ok, msg));
            wake_pipe(wake_w);
        });
    }

    fn trigger_git_pull(&mut self) {
        let Some(repo) = self.target_git_repo() else {
            self.set_status("No hay repositorio Git aquí", ACCENT_DIRTY, 4.0);
            return;
        };
        let nm = repo
            .file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        self.busy_msg = format!("Haciendo pull en {}…", nm);
        self.dirty_render = true;

        let tx = self.tx.clone();
        let wake_w = self.wake_w;
        thread::spawn(move || {
            let (ok, msg) = pull_repo(&repo);
            let _ = tx.send(BgEvent::GitOpDone(repo, ok, msg));
            wake_pipe(wake_w);
        });
    }

    // ── External app / TUI handoff ──────────────────────────────────────────
    fn run_external_tui(&mut self, program: &str, args: &[&str], cwd: Option<&Path>) {
        if self.headless {
            return;
        }
        let mut raw_saved: libc::termios = unsafe { std::mem::zeroed() };
        let has_tty = unsafe { libc::tcgetattr(libc::STDIN_FILENO, &mut raw_saved) } == 0;
        let mut stdout = io::stdout();
        let _ = write!(
            stdout,
            "{}\x1b[?1006l\x1b[?1000l\x1b[?25h\x1b[?1049l",
            kitty_clear_seq()
        );
        let _ = stdout.flush();
        self.kitty_has_image = false;

        // Restore exact original pre-raw termios for child TUI
        if let Some(ref orig) = self.orig_termios {
            restore_term(libc::STDIN_FILENO, orig);
        } else if has_tty {
            let mut cooked = raw_saved;
            cooked.c_lflag |=
                libc::ICANON | libc::ECHO | libc::ECHOE | libc::ECHOK | libc::ISIG | libc::IEXTEN;
            cooked.c_iflag |= libc::ICRNL | libc::IXON;
            cooked.c_oflag |= libc::OPOST;
            unsafe {
                libc::tcsetattr(libc::STDIN_FILENO, libc::TCSADRAIN, &cooked);
            }
        }

        let _ = Command::new(program)
            .args(args)
            .current_dir(cwd.unwrap_or(&self.cwd))
            .env("PATH", enriched_path())
            .status();

        if has_tty {
            unsafe {
                libc::tcsetattr(libc::STDIN_FILENO, libc::TCSADRAIN, &raw_saved);
            }
        }
        let _ = write!(stdout, "\x1b[?1049h\x1b[?25l\x1b[?1000h\x1b[?1006h");
        let _ = stdout.flush();
        self.git_cache.invalidate(None);
        self.last_preview_key.clear();
        self.dirty_render = true;
    }

    fn run_fuzzy_picker(&mut self, shell_cmd: &str) -> String {
        if self.headless {
            return String::new();
        }
        let mut raw_saved: libc::termios = unsafe { std::mem::zeroed() };
        let has_tty = unsafe { libc::tcgetattr(libc::STDIN_FILENO, &mut raw_saved) } == 0;
        let mut stdout = io::stdout();
        let _ = write!(
            stdout,
            "{}\x1b[?1006l\x1b[?1000l\x1b[?25h\x1b[?1049l",
            kitty_clear_seq()
        );
        let _ = stdout.flush();
        self.kitty_has_image = false;

        if let Some(ref orig) = self.orig_termios {
            restore_term(libc::STDIN_FILENO, orig);
        } else if has_tty {
            let mut cooked = raw_saved;
            cooked.c_lflag |=
                libc::ICANON | libc::ECHO | libc::ECHOE | libc::ECHOK | libc::ISIG | libc::IEXTEN;
            cooked.c_iflag |= libc::ICRNL | libc::IXON;
            cooked.c_oflag |= libc::OPOST;
            unsafe {
                libc::tcsetattr(libc::STDIN_FILENO, libc::TCSADRAIN, &cooked);
            }
        }

        let picked = Command::new("/bin/zsh")
            .args(["-lc", shell_cmd])
            .env("PATH", enriched_path())
            .stdin(Stdio::inherit())
            .stderr(Stdio::inherit())
            .output()
            .ok()
            .filter(|o| o.status.success())
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
            .unwrap_or_default();

        if has_tty {
            unsafe {
                libc::tcsetattr(libc::STDIN_FILENO, libc::TCSADRAIN, &raw_saved);
            }
        }
        let _ = write!(stdout, "\x1b[?1049h\x1b[?25l\x1b[?1000h\x1b[?1006h");
        let _ = stdout.flush();
        self.dirty_render = true;
        picked
    }

    fn play_audio_in_orb(&mut self, path: &Path, name: &str) {
        let p_str = path.to_string_lossy().into_owned();
        let body = serde_json::json!({
            "path": p_str,
            "title": name,
        })
        .to_string();

        let post_once = |b: &str| -> bool {
            use std::net::TcpStream;
            let Ok(mut stream) =
                TcpStream::connect_timeout(&"127.0.0.1:8767".parse().unwrap(), Duration::from_millis(500))
            else {
                return false;
            };
            let _ = stream.set_write_timeout(Some(Duration::from_secs(2)));
            let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
            let req = format!(
                "POST /api/play-local HTTP/1.1\r\nHost: 127.0.0.1:8767\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                b.len(),
                b
            );
            if stream.write_all(req.as_bytes()).is_err() {
                return false;
            }
            let _ = stream.flush();
            let mut resp = [0u8; 64];
            let n = io::Read::read(&mut stream, &mut resp).unwrap_or(0);
            n > 0 && std::str::from_utf8(&resp[..n]).map(|s| s.contains("200")).unwrap_or(false)
        };

        let mut ok = post_once(&body);
        if !ok {
            let yt_bin = home_dir().join("Scripts").join("bin").join("sequoia-yt");
            if yt_bin.is_file() {
                let _ = Command::new(&yt_bin)
                    .env("PATH", enriched_path())
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .spawn();
                for _ in 0..12 {
                    thread::sleep(Duration::from_millis(120));
                    if post_once(&body) {
                        ok = true;
                        break;
                    }
                }
            }
        }

        if ok {
            self.set_status(
                format!("♪ Reproduciendo en Sequoia Orb: {}", name),
                ACCENT_CLEAN,
                3.5,
            );
        } else {
            let _ = Command::new("open")
                .arg(path)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn();
            self.set_status(format!("Abriendo {} (app por defecto)", name), FG_SECONDARY, 2.5);
        }
    }

    fn open_entry(&mut self, entry: DirEntry) {
        if entry.is_dir {
            self.navigate_to(&entry.path, None);
            return;
        }
        let ext = entry.ext();
        if is_audio_ext(&ext) {
            self.play_audio_in_orb(&entry.path, &entry.name);
            return;
        }
        if is_pdf_ext(&ext) {
            let _ = Command::new("open")
                .args(["-a", "Skim"])
                .arg(&entry.path)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn();
            self.set_status(format!("Abriendo {} en Skim", entry.name), FG_SECONDARY, 2.5);
            return;
        }
        let name_low = entry.name.to_lowercase();
        let is_editable = is_tex_ext(&ext)
            || matches!(
                ext.as_str(),
                ".py"
                    | ".lua"
                    | ".js"
                    | ".mjs"
                    | ".cjs"
                    | ".jsx"
                    | ".ts"
                    | ".tsx"
                    | ".md"
                    | ".markdown"
                    | ".txt"
                    | ".json"
                    | ".toml"
                    | ".yaml"
                    | ".yml"
                    | ".ini"
                    | ".conf"
                    | ".cfg"
                    | ".sh"
                    | ".bash"
                    | ".zsh"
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
                    | ".typ"
                    | ".bib"
                    | ".cls"
                    | ".sty"
                    | ".sql"
                    | ".xml"
                    | ".env"
            )
            || matches!(name_low.as_str(), "makefile" | "dockerfile" | "readme" | "license");

        if is_editable {
            let nvim = resolve_bin("nvim", &["/opt/homebrew/bin/nvim"]);
            let p_str = entry.path.to_string_lossy().into_owned();
            self.run_external_tui(&nvim, &[&p_str], entry.path.parent());
            self.reload_dir(Some(&entry.path));
            if is_tex_ext(&ext) && self.watch_tex_path.as_deref() == Some(entry.path.as_path()) {
                self.poll_latex_watch();
            }
            return;
        }
        let _ = Command::new("open")
            .arg(&entry.path)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();
        self.set_status(format!("Abriendo {}", entry.name), FG_SECONDARY, 2.5);
    }

    fn open_in_nvim(&mut self) {
        let entry = self.current_entry().cloned();
        let target = entry
            .as_ref()
            .map(|e| e.path.clone())
            .unwrap_or_else(|| self.cwd.clone());
        let cwd = if target.is_dir() {
            target.clone()
        } else {
            target.parent().unwrap_or(&self.cwd).to_path_buf()
        };
        let nvim = resolve_bin("nvim", &["/opt/homebrew/bin/nvim"]);
        let t_str = target.to_string_lossy().into_owned();
        self.run_external_tui(&nvim, &[&t_str], Some(&cwd));
        self.reload_dir(entry.as_ref().map(|e| e.path.as_path()));
    }

    fn open_lazygit(&mut self) {
        let Some(repo) = self.target_git_repo() else {
            self.set_status("No hay repositorio Git en esta carpeta", ACCENT_DIRTY, 4.0);
            return;
        };
        let lg = resolve_bin("lazygit", &["/opt/homebrew/bin/lazygit"]);
        let r_str = repo.to_string_lossy().into_owned();
        self.run_external_tui(&lg, &["-p", &r_str], Some(&repo));
        self.git_cache.invalidate(Some(&repo));
        let keep = self.current_entry().map(|e| e.path.clone());
        self.reload_dir(keep.as_deref());
    }

    fn fuzzy_find_file(&mut self) {
        let fzf = resolve_bin("fzf", &["/opt/homebrew/bin/fzf"]);
        if !Path::new(&fzf).is_file() {
            self.set_status("fzf no está instalado", ACCENT_ERR, 4.0);
            return;
        }
        let fd_bin = resolve_bin("fd", &["/opt/homebrew/bin/fd"]);
        let cwd_q = shlex_quote(&self.cwd.to_string_lossy());
        let list_cmd = if Path::new(&fd_bin).is_file() {
            format!("{} --color=never --max-depth 5 . {}", fd_bin, cwd_q)
        } else {
            format!("find {} -maxdepth 4 -not -path '*/.git/*'", cwd_q)
        };
        let cmd = format!(
            "{} | {} --height=100% --reverse --prompt='Buscar > '",
            list_cmd, fzf
        );
        let picked = self.run_fuzzy_picker(&cmd);
        if !picked.is_empty() {
            let p = PathBuf::from(picked);
            if p.is_dir() {
                self.navigate_to(&p, None);
            } else if p.exists() {
                if let Some(parent) = p.parent() {
                    self.navigate_to(parent, Some(&p));
                }
            }
        }
    }

    fn fuzzy_zoxide(&mut self) {
        let zoxide = resolve_bin("zoxide", &["/opt/homebrew/bin/zoxide"]);
        let fzf = resolve_bin("fzf", &["/opt/homebrew/bin/fzf"]);
        if !Path::new(&zoxide).is_file() {
            self.set_status("zoxide no está instalado", ACCENT_ERR, 4.0);
            return;
        }
        if !Path::new(&fzf).is_file() {
            self.set_status("fzf no está instalado", ACCENT_ERR, 4.0);
            return;
        }
        let cmd = format!(
            "{} query -l | {} --height=100% --reverse --prompt='Ir a > '",
            zoxide, fzf
        );
        let picked = self.run_fuzzy_picker(&cmd);
        if !picked.is_empty() {
            let p = PathBuf::from(picked);
            if p.is_dir() {
                self.navigate_to(&p, None);
            }
        }
    }

    // ── File CRUD & native macOS operations ─────────────────────────────────
    fn create_item(&mut self, name: &str) {
        let raw = name.trim();
        if raw.is_empty() {
            return;
        }
        let is_dir = raw.ends_with('/');
        let clean = raw.trim_end_matches('/');
        if clean.is_empty() {
            return;
        }
        let target = self.cwd.join(clean);
        let res = if is_dir {
            fs::create_dir_all(&target)
        } else {
            if let Some(p) = target.parent() {
                let _ = fs::create_dir_all(p);
            }
            fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(&target)
                .map(|_| ())
        };
        match res {
            Ok(()) => {
                if is_dir {
                    self.set_status(format!("✓ Carpeta creada: {}/", clean), ACCENT_CLEAN, 4.0);
                } else {
                    self.set_status(format!("✓ Archivo creado: {}", clean), ACCENT_CLEAN, 4.0);
                }
                self.reload_dir(Some(&target));
            }
            Err(e) => self.set_status(format!("Error al crear: {}", e), ACCENT_ERR, 4.0),
        }
    }

    fn rename_item(&mut self, target: &Path, new_name: &str) {
        let clean = new_name.trim();
        let old_name = target
            .file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        if clean.is_empty() || clean == old_name {
            return;
        }
        let dest = target.parent().unwrap_or(&self.cwd).join(clean);
        if dest.exists() {
            self.set_status(format!("Ya existe '{}'", clean), ACCENT_DIRTY, 4.0);
            return;
        }
        match fs::rename(target, &dest) {
            Ok(()) => {
                self.set_status(format!("✓ Renombrado a {}", clean), ACCENT_CLEAN, 4.0);
                self.reload_dir(Some(&dest));
            }
            Err(e) => self.set_status(format!("Error al renombrar: {}", e), ACCENT_ERR, 4.0),
        }
    }

    fn trash_items(&mut self, targets: &[PathBuf]) {
        if targets.is_empty() {
            return;
        }
        let mut ok_count = 0usize;
        for t in targets {
            let ok = Command::new("/usr/bin/trash")
                .arg(t)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .map(|s| s.success())
                .unwrap_or(false);
            if ok {
                ok_count += 1;
                self.selected_paths.remove(t);
            }
        }
        if ok_count == targets.len() {
            let label = if ok_count == 1 {
                targets[0]
                    .file_name()
                    .map(|s| s.to_string_lossy().into_owned())
                    .unwrap_or_default()
            } else {
                format!("{} elementos", ok_count)
            };
            self.set_status(format!("✓ Enviado a Papelera: {}", label), ACCENT_CLEAN, 4.0);
        } else {
            self.set_status(
                format!("Solo se movieron {}/{} a Papelera", ok_count, targets.len()),
                ACCENT_DIRTY,
                4.0,
            );
        }
        self.reload_dir(None);
    }

    fn active_targets(&self) -> Vec<PathBuf> {
        if !self.selected_paths.is_empty() {
            let mut v: Vec<PathBuf> = self.selected_paths.iter().cloned().collect();
            v.sort();
            return v;
        }
        self.current_entry()
            .map(|e| vec![e.path.clone()])
            .unwrap_or_default()
    }

    fn do_airdrop(&mut self) {
        let targets = self.active_targets();
        if targets.is_empty() {
            self.set_status("Nada seleccionado", FG_MUTED, 3.0);
            return;
        }
        let (ok, msg) = share_airdrop(&targets);
        self.set_status(msg, if ok { ACCENT_AHEAD } else { ACCENT_ERR }, 4.0);
    }

    fn do_share_menu(&mut self) {
        let targets = self.active_targets();
        if targets.is_empty() {
            self.set_status("Nada seleccionado", FG_MUTED, 3.0);
            return;
        }
        let (ok, msg) = share_menu(&targets);
        self.set_status(msg, if ok { ACCENT_AHEAD } else { ACCENT_ERR }, 3.5);
    }

    fn do_copy_macos_files(&mut self) {
        let targets = self.active_targets();
        if targets.is_empty() {
            self.set_status("Nada seleccionado", FG_MUTED, 3.0);
            return;
        }
        let (ok, msg) = copy_files_to_macos_clipboard(&targets);
        self.set_status(msg, if ok { ACCENT_CLEAN } else { ACCENT_ERR }, 3.5);
    }

    fn do_duplicate(&mut self) {
        let targets = self.active_targets();
        if targets.is_empty() {
            return;
        }
        let (ok, msg, last) = duplicate_items(&targets);
        self.set_status(msg, if ok { ACCENT_CLEAN } else { ACCENT_ERR }, 3.5);
        self.reload_dir(last.as_deref());
    }

    fn do_compress_or_extract(&mut self) {
        let targets = self.active_targets();
        if targets.is_empty() {
            return;
        }
        let extracting = targets.len() == 1 && targets[0].is_file() && is_archive(&targets[0]);
        self.busy_msg = if extracting {
            let nm = targets[0]
                .file_name()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default();
            format!("Descomprimiendo {}…", nm)
        } else {
            "Comprimiendo en .zip…".to_string()
        };
        self.dirty_render = true;

        let cwd = self.cwd.clone();
        let tx = self.tx.clone();
        let wake_w = self.wake_w;
        thread::spawn(move || {
            let (ok, msg, res_path) = compress_or_extract(&targets, &cwd);
            let _ = tx.send(BgEvent::ZipDone(ok, msg, res_path));
            wake_pipe(wake_w);
        });
    }

    fn do_create_alias(&mut self) {
        let Some(entry) = self.current_entry().cloned() else {
            return;
        };
        let (ok, msg, dest) = create_symlink(&entry.path, None);
        self.set_status(msg, if ok { ACCENT_CLEAN } else { ACCENT_ERR }, 3.5);
        self.reload_dir(dest.as_deref());
    }

    fn open_open_with_modal(&mut self) {
        let Some(entry) = self.current_entry().cloned() else {
            return;
        };
        self.modal = Some(ModalState {
            kind: ModalKind::OpenWith,
            title: format!("Abrir con · {}", truncate_vis(&entry.name, 34)),
            input_text: String::new(),
            cursor: 0,
            repo_path: None,
            git_info: None,
            targets: vec![entry.path.clone()],
            prompt_only: false,
            menu_items: vec![(
                "e".into(),
                "Neovim (editor en terminal)".into(),
                "__NVIM__".into(),
            )],
            menu_idx: 0,
            info_rows: Vec::new(),
            loading: true,
        });
        self.dirty_render = true;

        let tx = self.tx.clone();
        let wake_w = self.wake_w;
        let path = entry.path;
        thread::spawn(move || {
            let apps = list_open_with_apps(&path);
            let _ = tx.send(BgEvent::OpenWithReady(path, apps));
            wake_pipe(wake_w);
        });
    }

    fn open_print_modal(&mut self) {
        let files: Vec<PathBuf> = self
            .active_targets()
            .into_iter()
            .filter(|p| p.is_file())
            .collect();
        if files.is_empty() {
            self.set_status("Selecciona un archivo para imprimir", ACCENT_DIRTY, 3.0);
            return;
        }
        let label = if files.len() == 1 {
            files[0]
                .file_name()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_else(|| "archivo".into())
        } else {
            format!("{} archivos", files.len())
        };
        self.modal = Some(ModalState {
            kind: ModalKind::Print,
            title: format!("Imprimir · {}", truncate_vis(&label, 34)),
            input_text: String::new(),
            cursor: 0,
            repo_path: None,
            git_info: None,
            targets: files.clone(),
            prompt_only: false,
            menu_items: Vec::new(),
            menu_idx: 0,
            info_rows: Vec::new(),
            loading: true,
        });
        self.dirty_render = true;

        let tx = self.tx.clone();
        let wake_w = self.wake_w;
        thread::spawn(move || {
            let printers = list_printers();
            let _ = tx.send(BgEvent::PrintersReady(files, printers));
            wake_pipe(wake_w);
        });
    }

    fn open_tags_modal(&mut self) {
        let targets = self.active_targets();
        if targets.is_empty() {
            return;
        }
        let label = if targets.len() == 1 {
            targets[0]
                .file_name()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default()
        } else {
            format!("{} elementos", targets.len())
        };
        self.modal = Some(ModalState {
            kind: ModalKind::Tags,
            title: format!("Etiquetas · {}", truncate_vis(&label, 34)),
            input_text: String::new(),
            cursor: 0,
            repo_path: None,
            git_info: None,
            targets,
            prompt_only: false,
            menu_items: Vec::new(),
            menu_idx: 0,
            info_rows: Vec::new(),
            loading: false,
        });
        self.dirty_render = true;
    }

    fn open_info_modal(&mut self) {
        let Some(entry) = self.current_entry().cloned() else {
            return;
        };
        let rows = get_item_info(&entry.path, false);
        self.modal = Some(ModalState {
            kind: ModalKind::Info,
            title: format!("Información · {}", truncate_vis(&entry.name, 32)),
            input_text: String::new(),
            cursor: 0,
            repo_path: None,
            git_info: None,
            targets: vec![entry.path.clone()],
            prompt_only: false,
            menu_items: Vec::new(),
            menu_idx: 0,
            info_rows: rows,
            loading: entry.is_dir,
        });
        self.dirty_render = true;

        if entry.is_dir {
            let tx = self.tx.clone();
            let wake_w = self.wake_w;
            let path = entry.path;
            thread::spawn(move || {
                let full_rows = get_item_info(&path, true);
                let _ = tx.send(BgEvent::InfoReady(path, full_rows));
                wake_pipe(wake_w);
            });
        }
    }

    fn open_actions_menu(&mut self) {
        let entry = self.current_entry().cloned();
        let targets = self.active_targets();
        if targets.is_empty() {
            return;
        }
        let is_single_arc = targets.len() == 1 && targets[0].is_file() && is_archive(&targets[0]);
        let zip_label = if is_single_arc {
            "Descomprimir aquí"
        } else {
            "Comprimir en .zip"
        };
        let mut items: Vec<(String, String, String)> = vec![
            ("↵".into(), "Abrir".into(), "open".into()),
            ("w".into(), "Abrir con…".into(), "open_with".into()),
            ("e".into(), "Abrir en Neovim".into(), "nvim".into()),
            ("␣".into(), "Vista rápida (Quick Look)".into(), "ql".into()),
            ("A".into(), "Compartir por AirDrop…".into(), "airdrop".into()),
            ("S".into(), "Compartir… (macOS)".into(), "share".into()),
            ("i".into(), "Obtener información".into(), "info".into()),
            ("T".into(), "Etiquetas de color…".into(), "tags".into()),
            (
                "C".into(),
                "Copiar archivo (Cmd+V macOS)".into(),
                "copy_macos".into(),
            ),
            ("r".into(), "Renombrar".into(), "rename".into()),
            ("Z".into(), zip_label.into(), "zip".into()),
            ("D".into(), "Duplicar".into(), "duplicate".into()),
            ("K".into(), "Crear alias (symlink)".into(), "alias".into()),
            ("d".into(), "Mover a la Papelera".into(), "trash".into()),
            ("O".into(), "Mostrar en Finder clásico".into(), "reveal".into()),
        ];
        if targets.iter().any(|p| p.is_file()) {
            items.insert(6, ("I".into(), "Imprimir…".into(), "print".into()));
        }
        if self.target_git_repo().is_some() {
            items.insert(6, ("P".into(), "Git Commit & Push…".into(), "git_push".into()));
        }
        if let Some(ref e) = entry {
            if is_tex_ext(&e.ext()) {
                items.insert(3, ("l".into(), "Compilar LaTeX ahora".into(), "latex".into()));
            } else if is_audio_ext(&e.ext()) {
                items.insert(
                    0,
                    ("♪".into(), "Reproducir en Sequoia Orb".into(), "play_orb".into()),
                );
            } else if e.ext() == ".ipynb" {
                items.insert(
                    0,
                    ("c".into(), "Abrir en Neovim (Colab/Molten)".into(), "open_colab_nvim".into()),
                );
            }
            if !e.is_dir {
                if matches!(e.ext().as_str(), ".pdf" | ".md" | ".txt" | ".docx" | ".tex") {
                    items.push(("N".into(), "Enviar a NotebookLM…".into(), "send_notebooklm".into()));
                }
                items.push(("U".into(), "Subir a Google Drive".into(), "upload_drive".into()));
            } else if e.path.join(".venv").is_dir() || e.path.join("venv").is_dir() {
                items.push(("p".into(), "Python: abrir Kitty con .venv".into(), "py_open_venv".into()));
            } else {
                items.push(("p".into(), "Python: crear .venv con uv aquí".into(), "py_create_venv".into()));
            }
        }
        let label = if targets.len() == 1 {
            entry
                .as_ref()
                .map(|e| e.name.clone())
                .unwrap_or_else(|| "Elemento".into())
        } else {
            format!("{} elementos", targets.len())
        };
        self.modal = Some(ModalState {
            kind: ModalKind::Actions,
            title: truncate_vis(&label, 48),
            input_text: String::new(),
            cursor: 0,
            repo_path: None,
            git_info: None,
            targets,
            prompt_only: false,
            menu_items: items,
            menu_idx: 0,
            info_rows: Vec::new(),
            loading: false,
        });
        self.dirty_render = true;
    }

    fn run_action_id(&mut self, action_id: &str) {
        let entry = self.current_entry().cloned();
        let modal_targets = self
            .modal
            .as_ref()
            .map(|m| m.targets.clone())
            .unwrap_or_default();
        self.modal = None;
        match action_id {
            "play_orb" => {
                if let Some(e) = entry {
                    self.play_audio_in_orb(&e.path, &e.name);
                }
            }
            "open" => {
                if let Some(e) = entry {
                    self.open_entry(e);
                }
            }
            "open_with" => self.open_open_with_modal(),
            "nvim" | "__NVIM__" => self.open_in_nvim(),
            "ql" => {
                if let Some(e) = entry {
                    let _ = Command::new("/usr/bin/qlmanage")
                        .args(["-p"])
                        .arg(&e.path)
                        .stdin(Stdio::null())
                        .stdout(Stdio::null())
                        .stderr(Stdio::null())
                        .spawn();
                }
            }
            "airdrop" => self.do_airdrop(),
            "share" => self.do_share_menu(),
            "print" => self.open_print_modal(),
            "PRINT_PREVIEW" => {
                let first = modal_targets
                    .iter()
                    .find(|p| p.is_file())
                    .cloned()
                    .or_else(|| entry.as_ref().map(|e| e.path.clone()));
                if let Some(p) = first {
                    let (ok, msg) = open_in_preview_for_print(&p);
                    self.set_status(msg, if ok { ACCENT_AHEAD } else { ACCENT_ERR }, 4.0);
                }
            }
            other if other.starts_with("PRINT:") => {
                let spec = &other["PRINT:".len()..];
                let (host_str, printer_name) = spec.split_once('|').unwrap_or(("", spec));
                let host_opt = if host_str.is_empty() {
                    None
                } else {
                    Some(host_str.to_string())
                };
                let printer = printer_name.to_string();
                let files: Vec<PathBuf> = if !modal_targets.is_empty() {
                    modal_targets.into_iter().filter(|p| p.is_file()).collect()
                } else {
                    entry
                        .map(|e| e.path)
                        .filter(|p| p.is_file())
                        .into_iter()
                        .collect()
                };
                if files.is_empty() {
                    self.set_status("No hay archivos válidos para imprimir", ACCENT_ERR, 3.5);
                    return;
                }
                self.busy_msg = format!("Enviando a {}…", printer);
                self.dirty_render = true;
                let tx = self.tx.clone();
                let wake_w = self.wake_w;
                thread::spawn(move || {
                    let (ok, msg) = print_files(&files, host_opt.as_deref(), &printer);
                    let _ = tx.send(BgEvent::PrintDone(ok, msg));
                    wake_pipe(wake_w);
                });
            }
            "info" => self.open_info_modal(),
            "tags" => self.open_tags_modal(),
            "copy_macos" => self.do_copy_macos_files(),
            "rename" => {
                if let Some(e) = entry {
                    let c = e.name.chars().count();
                    self.modal = Some(ModalState {
                        kind: ModalKind::Rename,
                        title: "Renombrar elemento".into(),
                        input_text: e.name,
                        cursor: c,
                        repo_path: None,
                        git_info: None,
                        targets: vec![e.path],
                        prompt_only: false,
                        menu_items: Vec::new(),
                        menu_idx: 0,
                        info_rows: Vec::new(),
                        loading: false,
                    });
                    self.dirty_render = true;
                }
            }
            "zip" => self.do_compress_or_extract(),
            "duplicate" => self.do_duplicate(),
            "alias" => self.do_create_alias(),
            "trash" => {
                let targets = self.active_targets();
                if !targets.is_empty() {
                    self.modal = Some(ModalState {
                        kind: ModalKind::Trash,
                        title: "Mover a la Papelera".into(),
                        input_text: String::new(),
                        cursor: 0,
                        repo_path: None,
                        git_info: None,
                        targets,
                        prompt_only: false,
                        menu_items: Vec::new(),
                        menu_idx: 0,
                        info_rows: Vec::new(),
                        loading: false,
                    });
                    self.dirty_render = true;
                }
            }
            "reveal" | "__REVEAL__" => {
                let target = entry
                    .as_ref()
                    .map(|e| e.path.clone())
                    .unwrap_or_else(|| self.cwd.clone());
                let _ = Command::new("open")
                    .args(["-R"])
                    .arg(target)
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .spawn();
            }
            "git_push" => self.open_git_push_modal(),
            "latex" => {
                if let Some(e) = entry {
                    self.trigger_latex_compile(Some(e.path));
                }
            }
            "send_notebooklm" => {
                if let Some(e) = entry {
                    let target = if is_tex_ext(&e.ext()) && sibling_pdf(&e.path).is_file() {
                        sibling_pdf(&e.path)
                    } else {
                        e.path
                    };
                    self.launch_notebooklm(Some(&target));
                }
            }
            "upload_drive" => {
                if let Some(e) = entry {
                    self.upload_local_entry_to_drive(e.path);
                }
            }
            "open_colab_nvim" => {
                if let Some(e) = entry {
                    let p_s = e.path.to_string_lossy().into_owned();
                    let nvim = resolve_bin("nvim", &["/opt/homebrew/bin/nvim"]);
                    self.run_external_tui(&nvim, &[&p_s], Some(&self.cwd.clone()));
                }
            }
            "py_open_venv" => {
                if let Some(e) = entry {
                    let vdir = if e.path.join(".venv").is_dir() {
                        e.path.join(".venv")
                    } else {
                        e.path.join("venv")
                    };
                    let env = PyEnvInfo {
                        name: e.name.clone(),
                        kind: PyEnvKind::ProjectVenv,
                        python_bin: vdir.join("bin").join("python"),
                        path: vdir,
                        project_dir: Some(e.path),
                        python_version: "?".into(),
                        size_bytes: None,
                    };
                    let (ok, msg) = open_kitty_with_env(&env);
                    self.set_status(msg, if ok { ACCENT_CLEAN } else { ACCENT_ERR }, 3.5);
                }
            }
            "py_create_venv" => {
                if let Some(e) = entry {
                    self.busy_msg = format!("Creando .venv con uv en {}…", e.name);
                    self.dirty_render = true;
                    let tx = self.tx.clone();
                    let wake_w = self.wake_w;
                    let dir = e.path;
                    thread::spawn(move || {
                        let (ok, msg) = create_uv_venv(&dir, None);
                        let _ = tx.send(BgEvent::PyOpDone(ok, msg, true));
                        wake_pipe(wake_w);
                    });
                }
            }
            other if other.starts_with("APP:") => {
                if let Some(e) = entry {
                    open_with_app(&e.path, &other[4..]);
                    self.set_status(format!("Abriendo {}…", e.name), FG_SECONDARY, 2.5);
                }
            }
            _ => {}
        }
    }

    fn paste_clipboard(&mut self) {
        if self.clipboard_paths.is_empty() {
            self.set_status("Portapapeles vacío", FG_MUTED, 3.0);
            return;
        }
        let mut done = 0usize;
        let mut last_dest: Option<PathBuf> = None;
        for src in self.clipboard_paths.clone() {
            if !src.exists() {
                continue;
            }
            let Some(fname) = src.file_name() else {
                continue;
            };
            let mut dest = self.cwd.join(fname);
            if self.clipboard_cut {
                if dest.exists() {
                    dest = unique_dest(&dest);
                }
                if fs::rename(&src, &dest).is_ok() {
                    done += 1;
                    last_dest = Some(dest);
                }
            } else {
                dest = unique_dest(&dest);
                let res = if src.is_dir() {
                    copy_dir_recursive(&src, &dest)
                } else {
                    fs::copy(&src, &dest).map(|_| ())
                };
                if res.is_ok() {
                    done += 1;
                    last_dest = Some(dest);
                }
            }
        }
        if self.clipboard_cut {
            self.clipboard_paths.clear();
            self.clipboard_cut = false;
        }
        self.set_status(
            format!("✓ Pegado(s): {}", done),
            if done > 0 { ACCENT_CLEAN } else { ACCENT_ERR },
            4.0,
        );
        self.reload_dir(last_dest.as_deref());
    }

    // ── Background event drain ──────────────────────────────────────────────
    fn drain_bg_events(&mut self) {
        while let Ok(ev) = self.rx.try_recv() {
            match ev {
                BgEvent::Redraw => {
                    self.schedule_preview();
                    self.dirty_render = true;
                }
                BgEvent::PreviewReady(state) => {
                    if state.key == self.last_preview_key {
                        if state.is_pdf && state.pdf_page != self.pdf_page {
                            self.pdf_page = state.pdf_page;
                        }
                        self.preview = state;
                        self.dirty_render = true;
                    }
                }
                BgEvent::LatexDone(tex_path, res) => {
                    self.compiling_tex.remove(&tex_path);
                    self.busy_msg.clear();
                    let ok = res.ok;
                    let elapsed = res.elapsed;
                    let first_err = res.errors.first().cloned().unwrap_or_else(|| {
                        "revisa el panel derecho".to_string()
                    });
                    self.last_latex_results.insert(tex_path.clone(), res);
                    if ok {
                        self.tex_preview_mode = "pdf";
                        let stem = tex_path
                            .file_stem()
                            .map(|s| s.to_string_lossy().into_owned())
                            .unwrap_or_default();
                        self.set_status(
                            format!("✓ PDF compilado: {}.pdf ({:.1}s)", stem, elapsed),
                            ACCENT_CLEAN,
                            5.0,
                        );
                    } else {
                        self.set_status(
                            format!(
                                "✗ Error LaTeX: {}",
                                first_err.chars().take(48).collect::<String>()
                            ),
                            ACCENT_ERR,
                            6.0,
                        );
                    }
                    self.reload_dir(Some(&tex_path));
                }
                BgEvent::GitPushModalReady(repo, info_opt) => {
                    self.busy_msg.clear();
                    let nm = repo
                        .file_name()
                        .map(|s| s.to_string_lossy().into_owned())
                        .unwrap_or_default();
                    let Some(info) = info_opt else {
                        self.set_status("No se pudo leer el estado de Git", ACCENT_ERR, 4.0);
                        continue;
                    };
                    if info.dirty == 0 && info.ahead == 0 {
                        self.set_status(
                            format!("✓ {} ({}) ya está al día", nm, info.branch),
                            ACCENT_CLEAN,
                            4.0,
                        );
                        continue;
                    }
                    let prompt_only = info.dirty == 0 && info.ahead > 0;
                    let title = if prompt_only {
                        format!("Git Push · {}", nm)
                    } else {
                        format!("Git Commit & Push · {}", nm)
                    };
                    self.modal = Some(ModalState {
                        kind: ModalKind::GitPush,
                        title,
                        input_text: String::new(),
                        cursor: 0,
                        repo_path: Some(info.root.clone()),
                        git_info: Some(info),
                        targets: Vec::new(),
                        prompt_only,
                        menu_items: Vec::new(),
                        menu_idx: 0,
                        info_rows: Vec::new(),
                        loading: false,
                    });
                    self.dirty_render = true;
                }
                BgEvent::GitOpDone(repo, ok, msg) => {
                    self.busy_msg.clear();
                    self.git_cache.invalidate(Some(&repo));
                    self.set_status(msg, if ok { ACCENT_CLEAN } else { ACCENT_ERR }, 5.5);
                    let keep = self.current_entry().map(|e| e.path.clone());
                    self.reload_dir(keep.as_deref());
                }
                BgEvent::ZipDone(ok, msg, res_path) => {
                    self.busy_msg.clear();
                    self.set_status(msg, if ok { ACCENT_CLEAN } else { ACCENT_ERR }, 4.5);
                    self.reload_dir(res_path.as_deref());
                }
                BgEvent::OpenWithReady(path, apps) => {
                    if let Some(ref mut m) = self.modal {
                        if m.kind == ModalKind::OpenWith && m.targets == vec![path] {
                            let mut items: Vec<(String, String, String)> =
                                vec![("e".into(), "Neovim (terminal)".into(), "__NVIM__".into())];
                            for app in apps.into_iter().take(12) {
                                let nm = if app.is_default {
                                    format!("{} (predet.)", app.name)
                                } else {
                                    app.name
                                };
                                items.push((" ".into(), nm, format!("APP:{}", app.path)));
                            }
                            items.push((
                                "O".into(),
                                "Mostrar en Finder clásico".into(),
                                "__REVEAL__".into(),
                            ));
                            m.menu_items = items;
                            m.loading = false;
                            self.dirty_render = true;
                        }
                    }
                }
                BgEvent::PrintersReady(files, printers) => {
                    if let Some(ref mut m) = self.modal {
                        if m.kind == ModalKind::Print && m.targets == files {
                            let has_aspire_direct = printers.iter().any(|p| {
                                p.host.is_some()
                                    || (p.name.to_lowercase().contains("dcpt310")
                                        && p.label.to_lowercase().contains("aspire"))
                            });
                            let mut items: Vec<(String, String, String)> = Vec::new();
                            for (i, p) in printers.into_iter().enumerate() {
                                let hint = if i == 0 { "↵" } else { " " };
                                let host = p.host.unwrap_or_default();
                                items.push((
                                    hint.into(),
                                    p.label,
                                    format!("PRINT:{}|{}", host, p.name),
                                ));
                            }
                            if !has_aspire_direct {
                                let hint = if items.is_empty() { "↵" } else { " " };
                                items.push((
                                    hint.into(),
                                    "Brother DCP-T310 · Aspire Wi-Fi (192.168.100.54)".into(),
                                    "PRINT:192.168.100.54:631|DCPT310".into(),
                                ));
                            }
                            items.push((
                                "v".into(),
                                "Abrir en Vista Previa (Cmd+P opciones…)".into(),
                                "PRINT_PREVIEW".into(),
                            ));
                            m.menu_items = items;
                            m.loading = false;
                            self.dirty_render = true;
                        }
                    }
                }
                BgEvent::PrintDone(ok, msg) => {
                    self.busy_msg.clear();
                    self.set_status(msg, if ok { ACCENT_CLEAN } else { ACCENT_ERR }, 4.5);
                    self.dirty_render = true;
                }
                BgEvent::InfoReady(path, rows) => {
                    if let Some(ref mut m) = self.modal {
                        if m.kind == ModalKind::Info && m.targets == vec![path] {
                            m.info_rows = rows;
                            m.loading = false;
                            self.dirty_render = true;
                        }
                    }
                }
                BgEvent::DriveLoaded(rel_path, status) => {
                    self.drive_loading = false;
                    self.busy_msg.clear();
                    match status {
                        DriveStatus::Ready(entries) => {
                            if self.drive_remote.is_none() {
                                self.drive_remote = detect_drive_remote();
                            }
                            self.drive_cache.insert(rel_path.clone(), entries.clone());
                            if rel_path == self.drive_path {
                                self.drive_entries = entries;
                                self.drive_selected_idx = self
                                    .drive_selected_idx
                                    .min(self.drive_entries.len().saturating_sub(1));
                                self.drive_status_note = None;
                            }
                        }
                        DriveStatus::NotInstalled => {
                            self.drive_entries.clear();
                            self.drive_status_note =
                                Some("rclone no está instalado (brew install rclone)".into());
                        }
                        DriveStatus::NotConfigured => {
                            self.drive_entries.clear();
                            self.drive_status_note = Some(
                                "Google Drive aún no está vinculado. Pulsa L para ejecutar rclone config (crea un remoto llamado gdrive de tipo drive).".into(),
                            );
                        }
                        DriveStatus::Error(msg) => {
                            self.drive_entries.clear();
                            self.drive_status_note = Some(msg);
                        }
                    }
                    self.dirty_render = true;
                }
                BgEvent::DriveActionDone(ok, msg, reload) => {
                    self.busy_msg.clear();
                    self.set_status(msg, if ok { ACCENT_CLEAN } else { ACCENT_ERR }, 4.5);
                    if reload && self.active_space == ActiveSpace::Drive {
                        self.drive_cache.invalidate(&self.drive_path);
                        self.load_drive_dir(&self.drive_path.clone(), true);
                    }
                }
                BgEvent::PyEnvsLoaded(envs) => {
                    self.py_loading = false;
                    self.busy_msg.clear();
                    self.py_envs = envs;
                    self.py_selected_idx = self
                        .py_selected_idx
                        .min(self.py_envs.len().saturating_sub(1));
                    self.request_selected_py_details();
                    self.dirty_render = true;
                }
                BgEvent::PyEnvSizeReady(path, sz) => {
                    if let Some(env) = self.py_envs.iter_mut().find(|e| e.path == path) {
                        env.size_bytes = Some(sz);
                        self.dirty_render = true;
                    }
                }
                BgEvent::PyEnvPackagesReady(path, pkgs) => {
                    self.py_packages_cache.insert(path, pkgs);
                    self.dirty_render = true;
                }
                BgEvent::PyOpDone(ok, msg, reload) => {
                    self.busy_msg.clear();
                    self.set_status(msg, if ok { ACCENT_CLEAN } else { ACCENT_ERR }, 4.5);
                    if reload {
                        if self.active_space == ActiveSpace::PythonEnvs {
                            self.enter_python_space(true);
                        } else {
                            let keep = self.current_entry().map(|e| e.path.clone());
                            self.reload_dir(keep.as_deref());
                        }
                    }
                }
            }
        }
    }

    // ── Input handling ──────────────────────────────────────────────────────
    fn move_selection(&mut self, delta: isize) {
        if self.entries.is_empty() {
            return;
        }
        let max_i = (self.entries.len() - 1) as isize;
        let next = (self.selected_idx as isize + delta).clamp(0, max_i) as usize;
        self.selected_idx = next;
        self.pdf_page = 1;
        self.preview_scroll = 0;
        self.schedule_preview();
        self.dirty_render = true;
    }

    fn handle_key(&mut self, key: &str) {
        if self.modal.is_some() {
            self.handle_modal_key(key);
            return;
        }

        if self.filter_active {
            match key {
                "ESC" => {
                    self.filter_active = false;
                    self.filter_query.clear();
                    if self.active_space == ActiveSpace::Local {
                        self.reload_dir(None);
                    } else {
                        self.drive_selected_idx = 0;
                        self.py_selected_idx = 0;
                        self.dirty_render = true;
                    }
                }
                "ENTER" | "DOWN" => {
                    self.filter_active = false;
                    self.dirty_render = true;
                }
                "BACKSPACE" => {
                    self.filter_query.pop();
                    if self.active_space == ActiveSpace::Local {
                        self.reload_dir(None);
                    } else {
                        self.drive_selected_idx = 0;
                        self.py_selected_idx = 0;
                        self.dirty_render = true;
                    }
                }
                "SPACE" => {
                    self.filter_query.push(' ');
                    if self.active_space == ActiveSpace::Local {
                        self.reload_dir(None);
                    } else {
                        self.drive_selected_idx = 0;
                        self.py_selected_idx = 0;
                        self.dirty_render = true;
                    }
                }
                k if k.chars().count() == 1 && k.chars().next().unwrap() >= ' ' => {
                    self.filter_query.push_str(k);
                    if self.active_space == ActiveSpace::Local {
                        self.reload_dir(None);
                    } else {
                        self.drive_selected_idx = 0;
                        self.py_selected_idx = 0;
                        self.dirty_render = true;
                    }
                }
                _ => {}
            }
            return;
        }

        if self.active_space == ActiveSpace::Drive {
            self.handle_drive_key(key);
            return;
        }
        if self.active_space == ActiveSpace::PythonEnvs {
            self.handle_python_key(key);
            return;
        }

        match key {
            "q" | "CTRL_C" => self.running = false,
            "ESC" => {
                if !self.filter_query.is_empty() {
                    self.filter_query.clear();
                    self.reload_dir(None);
                } else if !self.selected_paths.is_empty() {
                    self.selected_paths.clear();
                    self.set_status("Selección limpiada", FG_MUTED, 2.0);
                }
            }
            "?" => {
                self.modal = Some(ModalState {
                    kind: ModalKind::Help,
                    title: "Atajos · Sequoia Finder".into(),
                    input_text: String::new(),
                    cursor: 0,
                    repo_path: None,
                    git_info: None,
                    targets: Vec::new(),
                    prompt_only: false,
                    menu_items: Vec::new(),
                    menu_idx: 0,
                    info_rows: Vec::new(),
                    loading: false,
                });
                self.dirty_render = true;
            }
            "j" | "DOWN" => {
                let d = if self.view_mode == "cards" {
                    self.grid_cols as isize
                } else {
                    1
                };
                self.move_selection(d);
            }
            "k" | "UP" => {
                let d = if self.view_mode == "cards" {
                    -(self.grid_cols as isize)
                } else {
                    -1
                };
                self.move_selection(d);
            }
            "l" => {
                if let Some(e) = self.current_entry().cloned() {
                    if is_tex_ext(&e.ext()) {
                        self.trigger_latex_compile(Some(e.path));
                        return;
                    }
                    if self.view_mode == "cards" {
                        self.move_selection(1);
                    } else if e.is_dir {
                        self.navigate_to(&e.path, None);
                    }
                }
            }
            "RIGHT" => {
                if self.view_mode == "cards" {
                    self.move_selection(1);
                } else if let Some(e) = self.current_entry().cloned() {
                    if e.is_dir {
                        self.navigate_to(&e.path, None);
                    }
                }
            }
            "h" | "LEFT" => {
                if self.view_mode == "cards" {
                    self.move_selection(-1);
                } else if let Some(parent) = self.cwd.parent().filter(|p| *p != self.cwd) {
                    let cur = self.cwd.clone();
                    let par = parent.to_path_buf();
                    self.navigate_to(&par, Some(&cur));
                }
            }
            "BACKSPACE" | "-" => {
                if let Some(parent) = self.cwd.parent().filter(|p| *p != self.cwd) {
                    let cur = self.cwd.clone();
                    let par = parent.to_path_buf();
                    self.navigate_to(&par, Some(&cur));
                }
            }
            "ENTER" => {
                if let Some(e) = self.current_entry().cloned() {
                    self.open_entry(e);
                }
            }
            "g" => self.open_lazygit(),
            "G" | "END" => {
                if !self.entries.is_empty() {
                    self.selected_idx = self.entries.len() - 1;
                    self.schedule_preview();
                    self.dirty_render = true;
                }
            }
            "HOME" => {
                self.selected_idx = 0;
                self.schedule_preview();
                self.dirty_render = true;
            }
            "PGDN" => {
                let d = if self.view_mode == "cards" {
                    (self.grid_cols * 3) as isize
                } else {
                    10
                };
                self.move_selection(d);
            }
            "PGUP" => {
                let d = if self.view_mode == "cards" {
                    -((self.grid_cols * 3) as isize)
                } else {
                    -10
                };
                self.move_selection(d);
            }
            "v" => {
                self.view_mode = if self.view_mode == "cards" {
                    "columns"
                } else {
                    "cards"
                };
                self.scroll_row = 0;
                let lbl = if self.view_mode == "cards" {
                    "Tarjetas"
                } else {
                    "3 Columnas"
                };
                self.set_status(format!("Vista: {}", lbl), FG_SECONDARY, 2.0);
            }
            "b" => {
                self.show_sidebar = !self.show_sidebar;
                self.dirty_render = true;
            }
            "p" => {
                self.show_preview = !self.show_preview;
                self.dirty_render = true;
            }
            "." => {
                self.show_hidden = !self.show_hidden;
                let keep = self.current_entry().map(|e| e.path.clone());
                self.reload_dir(keep.as_deref());
                self.set_status(
                    if self.show_hidden {
                        "Ocultos: visibles"
                    } else {
                        "Ocultos: escondidos"
                    },
                    FG_SECONDARY,
                    2.0,
                );
            }
            "s" => {
                let idx = SORT_MODES
                    .iter()
                    .position(|&m| m == self.sort_mode)
                    .unwrap_or(0);
                self.sort_mode = SORT_MODES[(idx + 1) % SORT_MODES.len()];
                let keep = self.current_entry().map(|e| e.path.clone());
                self.reload_dir(keep.as_deref());
                self.set_status(
                    format!("Orden: {}", sort_label(self.sort_mode)),
                    FG_SECONDARY,
                    2.0,
                );
            }
            "/" => {
                self.filter_active = true;
                self.dirty_render = true;
            }
            "f" => self.fuzzy_find_file(),
            "z" => self.fuzzy_zoxide(),
            "e" => self.open_in_nvim(),
            "P" => self.open_git_push_modal(),
            "u" => self.trigger_git_pull(),
            "L" => self.toggle_latex_watch(),
            "TAB" => {
                if let Some(e) = self.current_entry() {
                    if is_tex_ext(&e.ext()) {
                        self.tex_preview_mode = if self.tex_preview_mode == "pdf" {
                            "source"
                        } else {
                            "pdf"
                        };
                        self.schedule_preview();
                        self.set_status(
                            format!(
                                "Preview LaTeX: {}",
                                if self.tex_preview_mode == "pdf" {
                                    "PDF"
                                } else {
                                    "Código .tex"
                                }
                            ),
                            ACCENT_AHEAD,
                            2.0,
                        );
                    } else if is_md_ext(&e.ext()) {
                        self.md_preview_mode = if self.md_preview_mode == "render" {
                            "source"
                        } else {
                            "render"
                        };
                        self.preview_scroll = 0;
                        self.schedule_preview();
                        self.set_status(
                            format!(
                                "Preview Markdown: {}",
                                if self.md_preview_mode == "render" {
                                    "Renderizado"
                                } else {
                                    "Código .md"
                                }
                            ),
                            ACCENT_AHEAD,
                            2.0,
                        );
                    }
                }
            }
            "[" => {
                if self.preview.is_pdf {
                    if self.pdf_page > 1 {
                        self.pdf_page -= 1;
                        self.schedule_preview();
                        self.dirty_render = true;
                    }
                } else {
                    let step = self.last_preview_rows.saturating_sub(3).max(6);
                    self.preview_scroll = self.preview_scroll.saturating_sub(step);
                    self.dirty_render = true;
                }
            }
            "]" => {
                if self.preview.is_pdf {
                    if self.pdf_page < self.preview.pdf_pages.max(1) {
                        self.pdf_page += 1;
                        self.schedule_preview();
                        self.dirty_render = true;
                    }
                } else {
                    let step = self.last_preview_rows.saturating_sub(3).max(6);
                    let max_scroll = self
                        .preview
                        .lines
                        .len()
                        .saturating_sub(self.last_preview_rows.saturating_sub(1).max(1));
                    self.preview_scroll = (self.preview_scroll + step).min(max_scroll);
                    self.dirty_render = true;
                }
            }
            "SPACE" => {
                if let Some(e) = self.current_entry().cloned() {
                    let _ = Command::new("/usr/bin/qlmanage")
                        .args(["-p"])
                        .arg(&e.path)
                        .stdin(Stdio::null())
                        .stdout(Stdio::null())
                        .stderr(Stdio::null())
                        .spawn();
                    self.set_status(format!("Quick Look: {}", e.name), FG_SECONDARY, 2.0);
                }
            }
            "o" => {
                if let Some(e) = self.current_entry().cloned() {
                    let mut cmd = Command::new("open");
                    if is_pdf_ext(&e.ext()) {
                        cmd.args(["-a", "Skim"]);
                    }
                    let _ = cmd
                        .arg(&e.path)
                        .stdin(Stdio::null())
                        .stdout(Stdio::null())
                        .stderr(Stdio::null())
                        .spawn();
                    self.set_status(format!("Abriendo {}", e.name), FG_SECONDARY, 2.0);
                }
            }
            "O" => {
                let target = self
                    .current_entry()
                    .map(|e| e.path.clone())
                    .unwrap_or_else(|| self.cwd.clone());
                let nm = target
                    .file_name()
                    .map(|s| s.to_string_lossy().into_owned())
                    .unwrap_or_default();
                let _ = Command::new("open")
                    .args(["-R"])
                    .arg(&target)
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .spawn();
                self.set_status(format!("Mostrando en Finder: {}", nm), FG_SECONDARY, 2.0);
            }
            "Y" => {
                let target = self
                    .current_entry()
                    .map(|e| e.path.to_string_lossy().into_owned())
                    .unwrap_or_else(|| self.cwd.to_string_lossy().into_owned());
                if let Ok(mut child) = Command::new("pbcopy")
                    .stdin(Stdio::piped())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .spawn()
                {
                    if let Some(mut stdin) = child.stdin.take() {
                        let _ = stdin.write_all(target.as_bytes());
                    }
                    let _ = child.wait();
                }
                self.set_status("✓ Ruta copiada", ACCENT_CLEAN, 2.5);
            }
            "a" => self.open_actions_menu(),
            "A" => self.do_airdrop(),
            "S" => self.do_share_menu(),
            "w" => self.open_open_with_modal(),
            "T" => self.open_tags_modal(),
            "i" => self.open_info_modal(),
            "I" => self.open_print_modal(),
            "D" => self.do_duplicate(),
            "Z" => self.do_compress_or_extract(),
            "C" => self.do_copy_macos_files(),
            "K" => self.do_create_alias(),
            "t" => {
                let shell = std::env::var("SHELL").unwrap_or_else(|_| "/bin/zsh".to_string());
                self.run_external_tui(&shell, &[], None);
                self.reload_dir(None);
            }
            "n" => {
                self.modal = Some(ModalState {
                    kind: ModalKind::New,
                    title: "Nuevo archivo o carpeta (termina en / para carpeta)".into(),
                    input_text: String::new(),
                    cursor: 0,
                    repo_path: None,
                    git_info: None,
                    targets: Vec::new(),
                    prompt_only: false,
                    menu_items: Vec::new(),
                    menu_idx: 0,
                    info_rows: Vec::new(),
                    loading: false,
                });
                self.dirty_render = true;
            }
            "r" => {
                if let Some(e) = self.current_entry().cloned() {
                    let c = e.name.chars().count();
                    self.modal = Some(ModalState {
                        kind: ModalKind::Rename,
                        title: "Renombrar elemento".into(),
                        input_text: e.name,
                        cursor: c,
                        repo_path: None,
                        git_info: None,
                        targets: vec![e.path],
                        prompt_only: false,
                        menu_items: Vec::new(),
                        menu_idx: 0,
                        info_rows: Vec::new(),
                        loading: false,
                    });
                    self.dirty_render = true;
                }
            }
            "d" | "DELETE" => {
                let targets = self.active_targets();
                if !targets.is_empty() {
                    self.modal = Some(ModalState {
                        kind: ModalKind::Trash,
                        title: "Mover a la Papelera".into(),
                        input_text: String::new(),
                        cursor: 0,
                        repo_path: None,
                        git_info: None,
                        targets,
                        prompt_only: false,
                        menu_items: Vec::new(),
                        menu_idx: 0,
                        info_rows: Vec::new(),
                        loading: false,
                    });
                    self.dirty_render = true;
                }
            }
            "m" => {
                if let Some(e) = self.current_entry().cloned() {
                    if !self.selected_paths.remove(&e.path) {
                        self.selected_paths.insert(e.path);
                    }
                    self.dirty_render = true;
                }
            }
            "y" => {
                let targets = self.active_targets();
                if !targets.is_empty() {
                    let n = targets.len();
                    self.clipboard_paths = targets;
                    self.clipboard_cut = false;
                    self.set_status(format!("Copiado(s): {}", n), FG_SECONDARY, 2.5);
                }
            }
            "x" => {
                let targets = self.active_targets();
                if !targets.is_empty() {
                    let n = targets.len();
                    self.clipboard_paths = targets;
                    self.clipboard_cut = true;
                    self.set_status(format!("Cortado(s): {}", n), ACCENT_DIRTY, 2.5);
                }
            }
            "c" => self.paste_clipboard(),
            "R" => {
                self.git_cache.invalidate(None);
                self.sidebar = build_sidebar_items();
                let keep = self.current_entry().map(|e| e.path.clone());
                self.reload_dir(keep.as_deref());
                self.set_status("Actualizado", FG_SECONDARY, 1.5);
            }
            k if k.len() == 1 && k.as_bytes()[0].is_ascii_digit() && k != "0" => {
                let num = (k.as_bytes()[0] - b'0') as usize;
                if let Some(it) = self.sidebar.iter().find(|it| it.shortcut == num).cloned() {
                    self.activate_sidebar_target(it.target);
                }
            }
            _ => {}
        }
    }

    fn handle_drive_key(&mut self, key: &str) {
        let len = self.filtered_drive_entries().len();
        match key {
            "q" | "CTRL_C" => self.running = false,
            "ESC" => {
                if !self.filter_query.is_empty() {
                    self.filter_query.clear();
                    self.drive_selected_idx = 0;
                    self.dirty_render = true;
                }
            }
            "j" | "DOWN" => {
                if len > 0 {
                    self.drive_selected_idx = (self.drive_selected_idx + 1).min(len - 1);
                    self.dirty_render = true;
                }
            }
            "k" | "UP" => {
                self.drive_selected_idx = self.drive_selected_idx.saturating_sub(1);
                self.dirty_render = true;
            }
            "HOME" => {
                self.drive_selected_idx = 0;
                self.dirty_render = true;
            }
            "G" | "END" => {
                if len > 0 {
                    self.drive_selected_idx = len - 1;
                    self.dirty_render = true;
                }
            }
            "ENTER" | "l" | "RIGHT" => {
                if let Some(e) = self.current_drive_entry() {
                    self.open_drive_entry(e);
                }
            }
            "h" | "LEFT" | "BACKSPACE" | "-" => self.drive_go_up(),
            "d" => self.download_selected_drive_entry(),
            "x" | "DELETE" => {
                if let Some(entry) = self.current_drive_entry() {
                    self.pending_drive_trash = Some(entry.clone());
                    self.modal = Some(ModalState {
                        kind: ModalKind::DriveTrashConfirm,
                        title: "Papelera de Google Drive".into(),
                        input_text: entry.name,
                        cursor: 0,
                        repo_path: None,
                        git_info: None,
                        targets: Vec::new(),
                        prompt_only: true,
                        menu_items: Vec::new(),
                        menu_idx: 0,
                        info_rows: Vec::new(),
                        loading: false,
                    });
                    self.dirty_render = true;
                }
            }
            "o" => {
                let fid = self.drive_folder_ids.get(&self.drive_path).map(|s| s.as_str());
                let rem = self.drive_remote.clone().unwrap_or_else(|| "gdrive".into());
                let (ok, msg) = open_drive_folder_web(&rem, &self.drive_path, fid);
                self.set_status(msg, if ok { ACCENT_AHEAD } else { ACCENT_ERR }, 3.0);
            }
            "n" => {
                self.launch_notebooklm(None);
            }
            "r" | "R" => self.enter_drive_space(true),
            "L" => {
                let rc = rclone_bin();
                self.run_external_tui(&rc, &["config"], None);
                self.enter_drive_space(true);
            }
            "/" => {
                self.filter_active = true;
                self.dirty_render = true;
            }
            "b" => {
                self.show_sidebar = !self.show_sidebar;
                self.dirty_render = true;
            }
            "p" => {
                self.show_preview = !self.show_preview;
                self.dirty_render = true;
            }
            "?" => {
                self.modal = Some(ModalState {
                    kind: ModalKind::Help,
                    title: "Atajos · Sequoia Finder".into(),
                    input_text: String::new(),
                    cursor: 0,
                    repo_path: None,
                    git_info: None,
                    targets: Vec::new(),
                    prompt_only: false,
                    menu_items: Vec::new(),
                    menu_idx: 0,
                    info_rows: Vec::new(),
                    loading: false,
                });
                self.dirty_render = true;
            }
            k if k.len() == 1 && k.as_bytes()[0].is_ascii_digit() && k != "0" => {
                let num = (k.as_bytes()[0] - b'0') as usize;
                if let Some(it) = self.sidebar.iter().find(|it| it.shortcut == num).cloned() {
                    self.activate_sidebar_target(it.target);
                }
            }
            _ => {}
        }
    }

    fn handle_python_key(&mut self, key: &str) {
        let len = self.filtered_py_envs().len();
        match key {
            "q" | "CTRL_C" => self.running = false,
            "ESC" => {
                if !self.filter_query.is_empty() {
                    self.filter_query.clear();
                    self.py_selected_idx = 0;
                    self.dirty_render = true;
                }
            }
            "j" | "DOWN" => {
                if len > 0 {
                    self.py_selected_idx = (self.py_selected_idx + 1).min(len - 1);
                    self.request_selected_py_details();
                    self.dirty_render = true;
                }
            }
            "k" | "UP" => {
                self.py_selected_idx = self.py_selected_idx.saturating_sub(1);
                self.request_selected_py_details();
                self.dirty_render = true;
            }
            "HOME" => {
                self.py_selected_idx = 0;
                self.request_selected_py_details();
                self.dirty_render = true;
            }
            "G" | "END" => {
                if len > 0 {
                    self.py_selected_idx = len - 1;
                    self.request_selected_py_details();
                    self.dirty_render = true;
                }
            }
            "ENTER" | "l" => {
                if let Some(env) = self.current_py_env() {
                    let (ok, msg) = open_kitty_with_env(&env);
                    self.set_status(msg, if ok { ACCENT_CLEAN } else { ACCENT_ERR }, 3.5);
                }
            }
            "a" | "n" => {
                self.modal = Some(ModalState {
                    kind: ModalKind::PyCreate,
                    title: "Nuevo entorno Python".into(),
                    input_text: String::new(),
                    cursor: 0,
                    repo_path: None,
                    git_info: None,
                    targets: Vec::new(),
                    prompt_only: false,
                    menu_items: Vec::new(),
                    menu_idx: 0,
                    info_rows: Vec::new(),
                    loading: false,
                });
                self.dirty_render = true;
            }
            "i" => {
                if let Some(env) = self.current_py_env() {
                    self.modal = Some(ModalState {
                        kind: ModalKind::PyInstall,
                        title: format!("Instalar paquete en {}", truncate_vis(&env.name, 28)),
                        input_text: String::new(),
                        cursor: 0,
                        repo_path: Some(env.path.clone()),
                        git_info: None,
                        targets: Vec::new(),
                        prompt_only: false,
                        menu_items: Vec::new(),
                        menu_idx: 0,
                        info_rows: Vec::new(),
                        loading: false,
                    });
                    self.dirty_render = true;
                }
            }
            "x" | "d" | "DELETE" => {
                if let Some(env) = self.current_py_env() {
                    if env.kind == PyEnvKind::Conda && env.name == "base" {
                        self.set_status("No se puede eliminar conda 'base'", ACCENT_DIRTY, 3.5);
                        return;
                    }
                    self.modal = Some(ModalState {
                        kind: ModalKind::PyRemoveConfirm,
                        title: "Eliminar entorno Python".into(),
                        input_text: env.name.clone(),
                        cursor: 0,
                        repo_path: Some(env.path.clone()),
                        git_info: None,
                        targets: Vec::new(),
                        prompt_only: true,
                        menu_items: Vec::new(),
                        menu_idx: 0,
                        info_rows: Vec::new(),
                        loading: false,
                    });
                    self.dirty_render = true;
                }
            }
            "c" => {
                self.busy_msg = "Limpiando cachés de uv y conda…".into();
                self.dirty_render = true;
                let tx = self.tx.clone();
                let wake_w = self.wake_w;
                thread::spawn(move || {
                    let (ok, msg) = clean_python_caches();
                    let _ = tx.send(BgEvent::PyOpDone(ok, msg, false));
                    wake_pipe(wake_w);
                });
            }
            "r" | "R" => self.enter_python_space(true),
            "/" => {
                self.filter_active = true;
                self.dirty_render = true;
            }
            "b" => {
                self.show_sidebar = !self.show_sidebar;
                self.dirty_render = true;
            }
            "p" => {
                self.show_preview = !self.show_preview;
                self.dirty_render = true;
            }
            "?" => {
                self.modal = Some(ModalState {
                    kind: ModalKind::Help,
                    title: "Atajos · Sequoia Finder".into(),
                    input_text: String::new(),
                    cursor: 0,
                    repo_path: None,
                    git_info: None,
                    targets: Vec::new(),
                    prompt_only: false,
                    menu_items: Vec::new(),
                    menu_idx: 0,
                    info_rows: Vec::new(),
                    loading: false,
                });
                self.dirty_render = true;
            }
            k if k.len() == 1 && k.as_bytes()[0].is_ascii_digit() && k != "0" => {
                let num = (k.as_bytes()[0] - b'0') as usize;
                if let Some(it) = self.sidebar.iter().find(|it| it.shortcut == num).cloned() {
                    self.activate_sidebar_target(it.target);
                }
            }
            _ => {}
        }
    }

    fn handle_modal_key(&mut self, key: &str) {
        let Some(m) = self.modal.clone() else {
            return;
        };
        match m.kind {
            ModalKind::Help => {
                if matches!(key, "ESC" | "ENTER" | "q" | "?") {
                    self.modal = None;
                    self.dirty_render = true;
                }
            }
            ModalKind::Info => {
                if matches!(key, "ESC" | "ENTER" | "q" | "i") {
                    self.modal = None;
                    self.dirty_render = true;
                }
            }
            ModalKind::Tags => match key {
                "ESC" | "ENTER" | "q" | "T" => {
                    self.modal = None;
                    self.dirty_render = true;
                }
                "j" | "DOWN" => {
                    if let Some(ref mut md) = self.modal {
                        md.menu_idx = (md.menu_idx + 1) % FINDER_TAGS.len();
                    }
                    self.dirty_render = true;
                }
                "k" | "UP" => {
                    if let Some(ref mut md) = self.modal {
                        md.menu_idx = (md.menu_idx + FINDER_TAGS.len() - 1) % FINDER_TAGS.len();
                    }
                    self.dirty_render = true;
                }
                "0" => {
                    for t in &m.targets {
                        write_finder_tags(t, &[]);
                    }
                    self.set_status("Etiquetas eliminadas", FG_MUTED, 2.5);
                    self.reload_dir(m.targets.first().map(|p| p.as_path()));
                }
                k => {
                    let chosen = if k == "SPACE" {
                        Some(m.menu_idx)
                    } else if k.len() == 1 && (b'1'..=b'7').contains(&k.as_bytes()[0]) {
                        Some((k.as_bytes()[0] - b'1') as usize)
                    } else {
                        None
                    };
                    if let Some(idx) = chosen {
                        let (t_name, t_code, _) = FINDER_TAGS[idx];
                        let mut added_any = false;
                        for t in &m.targets {
                            let (_, added, _) = toggle_finder_tag(t, t_name, t_code);
                            added_any |= added;
                        }
                        self.set_status(
                            format!(
                                "Etiqueta '{}' {}",
                                t_name,
                                if added_any { "aplicada" } else { "quitada" }
                            ),
                            tag_color_by_index(t_code),
                            2.5,
                        );
                        self.reload_dir(m.targets.first().map(|p| p.as_path()));
                    }
                }
            },
            ModalKind::Actions | ModalKind::OpenWith | ModalKind::Print => {
                if matches!(key, "ESC" | "q") {
                    self.modal = None;
                    self.dirty_render = true;
                    return;
                }
                if m.menu_items.is_empty() {
                    return;
                }
                match key {
                    "j" | "DOWN" => {
                        if let Some(ref mut md) = self.modal {
                            md.menu_idx = (md.menu_idx + 1) % md.menu_items.len();
                        }
                        self.dirty_render = true;
                    }
                    "k" | "UP" => {
                        if let Some(ref mut md) = self.modal {
                            md.menu_idx =
                                (md.menu_idx + md.menu_items.len() - 1) % md.menu_items.len();
                        }
                        self.dirty_render = true;
                    }
                    "ENTER" => {
                        let act = m.menu_items[m.menu_idx].2.clone();
                        self.run_action_id(&act);
                    }
                    k if matches!(m.kind, ModalKind::Actions | ModalKind::Print) => {
                        if let Some((_, _, act)) = m.menu_items.iter().find(|(kh, _, _)| kh == k) {
                            let act = act.clone();
                            self.run_action_id(&act);
                        }
                    }
                    _ => {}
                }
            }
            ModalKind::DriveTrashConfirm => match key {
                "ESC" | "n" | "N" => {
                    self.modal = None;
                    self.pending_drive_trash = None;
                    self.dirty_render = true;
                }
                "ENTER" | "y" | "Y" => {
                    self.modal = None;
                    if let Some(entry) = self.pending_drive_trash.take() {
                        let Some(rem) = self.drive_remote.clone().or_else(detect_drive_remote) else {
                            self.set_status("Configura rclone primero (pulsa L)", ACCENT_DIRTY, 4.0);
                            return;
                        };
                        self.busy_msg = format!("Enviando {} a Papelera de Drive…", entry.name);
                        self.dirty_render = true;
                        let tx = self.tx.clone();
                        let wake_w = self.wake_w;
                        thread::spawn(move || {
                            let (ok, msg) = trash_drive_entry(&rem, &entry);
                            let _ = tx.send(BgEvent::DriveActionDone(ok, msg, true));
                            wake_pipe(wake_w);
                        });
                    }
                }
                _ => {}
            },
            ModalKind::Trash | ModalKind::PyRemoveConfirm => match key {
                "ESC" | "n" | "N" => {
                    self.modal = None;
                    self.dirty_render = true;
                }
                "ENTER" | "y" | "Y" => {
                    self.modal = None;
                    if m.kind == ModalKind::Trash {
                        self.trash_items(&m.targets);
                    } else if let Some(rp) = m.repo_path {
                        if let Some(env) = self.py_envs.iter().find(|e| e.path == rp).cloned() {
                            self.busy_msg = format!("Eliminando entorno '{}'…", env.name);
                            self.dirty_render = true;
                            let tx = self.tx.clone();
                            let wake_w = self.wake_w;
                            thread::spawn(move || {
                                let (ok, msg) = remove_python_env(&env);
                                let _ = tx.send(BgEvent::PyOpDone(ok, msg, true));
                                wake_pipe(wake_w);
                            });
                        }
                    }
                }
                _ => {}
            },
            ModalKind::GitPush if m.prompt_only => match key {
                "ESC" | "n" | "N" => {
                    self.modal = None;
                    self.dirty_render = true;
                }
                "ENTER" | "y" | "Y" => {
                    if let Some(rp) = m.repo_path {
                        self.execute_git_push(rp, String::new());
                    }
                }
                _ => {}
            },
            ModalKind::GitPush | ModalKind::New | ModalKind::Rename | ModalKind::PyCreate | ModalKind::PyInstall => match key {
                "ESC" => {
                    self.modal = None;
                    self.dirty_render = true;
                }
                "ENTER" => match m.kind {
                    ModalKind::GitPush => {
                        if m.input_text.trim().is_empty() {
                            self.set_status("Escribe un mensaje de commit", ACCENT_DIRTY, 2.5);
                            return;
                        }
                        if let Some(rp) = m.repo_path {
                            self.execute_git_push(rp, m.input_text);
                        }
                    }
                    ModalKind::New => {
                        self.modal = None;
                        self.create_item(&m.input_text);
                    }
                    ModalKind::Rename => {
                        self.modal = None;
                        if let Some(t) = m.targets.first() {
                            self.rename_item(t, &m.input_text);
                        }
                    }
                    ModalKind::PyCreate => {
                        self.modal = None;
                        self.spawn_py_create(&m.input_text);
                    }
                    ModalKind::PyInstall => {
                        self.modal = None;
                        let pkg = m.input_text.trim().to_string();
                        if !pkg.is_empty() {
                            if let Some(rp) = m.repo_path {
                                if let Some(env) = self.py_envs.iter().find(|e| e.path == rp).cloned() {
                                    self.busy_msg = format!("Instalando '{}' en {}…", pkg, env.name);
                                    self.dirty_render = true;
                                    let tx = self.tx.clone();
                                    let wake_w = self.wake_w;
                                    thread::spawn(move || {
                                        let (ok, msg) = install_package_in_env(&env, &pkg);
                                        let _ = tx.send(BgEvent::PyOpDone(ok, msg, true));
                                        wake_pipe(wake_w);
                                    });
                                }
                            }
                        }
                    }
                    _ => {}
                },
                "BACKSPACE" => {
                    if let Some(ref mut md) = self.modal {
                        if md.cursor > 0 {
                            let start = char_to_byte_idx(&md.input_text, md.cursor - 1);
                            let end = char_to_byte_idx(&md.input_text, md.cursor);
                            md.input_text.replace_range(start..end, "");
                            md.cursor -= 1;
                            self.dirty_render = true;
                        }
                    }
                }
                "DELETE" => {
                    if let Some(ref mut md) = self.modal {
                        let len = md.input_text.chars().count();
                        if md.cursor < len {
                            let start = char_to_byte_idx(&md.input_text, md.cursor);
                            let end = char_to_byte_idx(&md.input_text, md.cursor + 1);
                            md.input_text.replace_range(start..end, "");
                            self.dirty_render = true;
                        }
                    }
                }
                "LEFT" => {
                    if let Some(ref mut md) = self.modal {
                        md.cursor = md.cursor.saturating_sub(1);
                        self.dirty_render = true;
                    }
                }
                "RIGHT" => {
                    if let Some(ref mut md) = self.modal {
                        let len = md.input_text.chars().count();
                        md.cursor = (md.cursor + 1).min(len);
                        self.dirty_render = true;
                    }
                }
                "HOME" => {
                    if let Some(ref mut md) = self.modal {
                        md.cursor = 0;
                        self.dirty_render = true;
                    }
                }
                "END" => {
                    if let Some(ref mut md) = self.modal {
                        md.cursor = md.input_text.chars().count();
                        self.dirty_render = true;
                    }
                }
                "SPACE" => {
                    if let Some(ref mut md) = self.modal {
                        let bidx = char_to_byte_idx(&md.input_text, md.cursor);
                        md.input_text.insert(bidx, ' ');
                        md.cursor += 1;
                        self.dirty_render = true;
                    }
                }
                k if k.chars().count() == 1 && k.chars().next().unwrap() >= ' ' => {
                    if let Some(ref mut md) = self.modal {
                        let bidx = char_to_byte_idx(&md.input_text, md.cursor);
                        md.input_text.insert_str(bidx, k);
                        md.cursor += 1;
                        self.dirty_render = true;
                    }
                }
                _ => {}
            },
        }
    }

    fn handle_mouse(&mut self, btn: u32, col: usize, row: usize, kind: char) {
        if self.modal.is_some() {
            return;
        }
        if kind == 'M' && btn == 64 {
            let d = if self.view_mode == "cards" {
                -(self.grid_cols as isize)
            } else {
                -3
            };
            self.move_selection(d);
            return;
        }
        if kind == 'M' && btn == 65 {
            let d = if self.view_mode == "cards" {
                self.grid_cols as isize
            } else {
                3
            };
            self.move_selection(d);
            return;
        }
        if kind != 'M' || (btn != 0 && btn != 2) {
            return;
        }
        let now = Instant::now();
        let regions = self.click_regions.clone();
        for reg in regions {
            if row >= reg.row && row <= reg.row_end && col >= reg.col_start && col <= reg.col_end {
                match reg.kind {
                    "sidebar" => {
                        if btn == 0 {
                            if let Some(it) = self.sidebar.get(reg.index).cloned() {
                                self.activate_sidebar_target(it.target);
                            }
                        }
                        return;
                    }
                    "drive_entry" => {
                        let list_len = self.filtered_drive_entries().len();
                        if reg.index < list_len {
                            self.drive_selected_idx = reg.index;
                            self.dirty_render = true;
                            if btn == 0 {
                                if let Some(e) = self.current_drive_entry() {
                                    self.open_drive_entry(e);
                                }
                            }
                        }
                        return;
                    }
                    "py_env" => {
                        let list_len = self.filtered_py_envs().len();
                        if reg.index < list_len {
                            self.py_selected_idx = reg.index;
                            self.request_selected_py_details();
                            self.dirty_render = true;
                            let is_double = self.last_click.1 == "py_env"
                                && self.last_click.2 == reg.index
                                && now.duration_since(self.last_click.0)
                                    < Duration::from_millis(420);
                            self.last_click = (now, "py_env", reg.index);
                            if is_double {
                                if let Some(env) = self.current_py_env() {
                                    let (ok, msg) = open_kitty_with_env(&env);
                                    self.set_status(msg, if ok { ACCENT_CLEAN } else { ACCENT_ERR }, 3.5);
                                }
                            }
                        }
                        return;
                    }
                    "parent" => {
                        if btn == 0 {
                            if let Some(pe) = self.parent_entries.get(reg.index).cloned() {
                                if pe.is_dir {
                                    self.navigate_to(&pe.path, None);
                                }
                            }
                        }
                        return;
                    }
                    "entry" => {
                        if reg.index < self.entries.len() {
                            self.selected_idx = reg.index;
                            self.pdf_page = 1;
                            self.preview_scroll = 0;
                            self.schedule_preview();
                            self.dirty_render = true;
                            if btn == 2 {
                                self.open_actions_menu();
                                return;
                            }
                            let is_double = self.last_click.1 == "entry"
                                && self.last_click.2 == reg.index
                                && now.duration_since(self.last_click.0)
                                    < Duration::from_millis(420);
                            self.last_click = (now, "entry", reg.index);
                            if is_double {
                                let e = self.entries[reg.index].clone();
                                self.open_entry(e);
                            }
                        }
                        return;
                    }
                    _ => {}
                }
            }
        }
    }

    // ── Layout & Rendering ──────────────────────────────────────────────────
    fn pane_widths(&self, total_w: usize) -> (usize, usize, usize) {
        let sb_w = if self.show_sidebar && total_w >= 78 {
            22
        } else {
            0
        };
        let pv_w = if self.show_preview && total_w >= 64 {
            ((total_w as f64 * 0.34) as usize).clamp(28, 52)
        } else {
            0
        };
        let sep_cols = (if sb_w > 0 { 1 } else { 0 }) + (if pv_w > 0 { 1 } else { 0 });
        let center_w = total_w.saturating_sub(sb_w + pv_w + sep_cols).max(20);
        (sb_w, center_w, pv_w)
    }

    fn entry_subtitle(&self, entry: &DirEntry) -> (String, &'static str) {
        if entry.is_dir {
            if entry.is_git {
                if let Some(gi) = self.git_cache.get(&entry.path, false) {
                    return (gi.badge_text(), gi.badge_color());
                }
                return ("git · …".to_string(), FG_FAINT);
            }
            if entry.has_tex {
                let cnt = if entry.item_count >= 0 {
                    format!(" · {} elem.", entry.item_count)
                } else {
                    String::new()
                };
                return (format!("TeX{}", cnt), ACCENT_AHEAD);
            }
            if let Some(ref pyb) = entry.py_badge {
                return (pyb.clone(), ACCENT_CLEAN);
            }
            if entry.item_count == 0 {
                return ("vacía".to_string(), FG_FAINT);
            }
            if entry.item_count > 0 {
                return (format!("{} elem.", entry.item_count), FG_MUTED);
            }
            return ("carpeta".to_string(), FG_FAINT);
        }

        let ext = entry.ext();
        if is_tex_ext(&ext) {
            if self.watch_tex_path.as_deref() == Some(entry.path.as_path()) {
                return ("⟳ Watch".to_string(), ACCENT_AHEAD);
            }
            if let Some(lr) = self.last_latex_results.get(&entry.path) {
                if !lr.ok {
                    return ("LaTeX · error".to_string(), ACCENT_ERR);
                }
            }
            if !sibling_pdf(&entry.path).is_file() {
                return ("LaTeX · sin PDF".to_string(), ACCENT_DIRTY);
            }
            if is_pdf_stale(&entry.path) {
                return ("LaTeX · PDF viejo".to_string(), ACCENT_DIRTY);
            }
            return ("LaTeX · PDF ✓".to_string(), ACCENT_CLEAN);
        }

        if is_md_ext(&ext) {
            return (format!("MD · {}", format_size(entry.size)), FG_MUTED);
        }

        if is_pdf_ext(&ext) {
            return (format!("PDF · {}", format_size(entry.size)), ACCENT_ERR);
        }

        if is_audio_ext(&ext) {
            let ext_label = if ext.len() > 1 {
                ext[1..].to_uppercase()
            } else {
                "AUDIO".to_string()
            };
            return (
                format!("♪ {} · {}", ext_label, format_size(entry.size)),
                ACCENT_CLEAN,
            );
        }

        let ext_label = if ext.len() > 1 {
            ext[1..].to_uppercase()
        } else {
            "ARCH".to_string()
        };
        (
            format!("{} · {}", ext_label, format_size(entry.size)),
            FG_MUTED,
        )
    }

    fn render_header(&self, total_w: usize) -> String {
        if self.active_space == ActiveSpace::Drive {
            let p = if self.drive_path.is_empty() {
                "Mi unidad".to_string()
            } else {
                format!("Mi unidad / {}", self.drive_path)
            };
            let rem = self.drive_remote.as_deref().unwrap_or("sin vincular");
            let right_txt = format!("{}{} · r:refrescar {}", fg(FG_MUTED), rem, RESET);
            let right_vis = display_width(&right_txt);
            let left_w = total_w.saturating_sub(right_vis + 6).max(10);
            let left = format!(
                "{}{}{} \u{f0c2}  Drive / {}{}{}",
                bg(BG_HEADER),
                BOLD,
                fg(FG_PRIMARY),
                truncate_vis(&p, left_w),
                RESET,
                bg(BG_HEADER)
            );
            let gap = total_w
                .saturating_sub(display_width(&left) + right_vis)
                .max(1);
            return format!("{}{}{}{}", left, " ".repeat(gap), right_txt, RESET);
        }
        if self.active_space == ActiveSpace::PythonEnvs {
            let right_txt = format!("{}{} entornos · uv/conda/.venv {}", fg(FG_MUTED), self.py_envs.len(), RESET);
            let right_vis = display_width(&right_txt);
            let left = format!(
                "{}{}{} \u{e73c}  Entornos Python{}{}",
                bg(BG_HEADER),
                BOLD,
                fg(FG_PRIMARY),
                RESET,
                bg(BG_HEADER)
            );
            let gap = total_w
                .saturating_sub(display_width(&left) + right_vis)
                .max(1);
            return format!("{}{}{}{}", left, " ".repeat(gap), right_txt, RESET);
        }

        let crumb = shorten_home(&self.cwd);
        let mode_lbl = if self.view_mode == "cards" {
            "Tarjetas"
        } else {
            "Columnas"
        };
        let mut git_pill = String::new();
        if let Some(enc) = find_enclosing_repo(&self.cwd) {
            if let Some(gi) = self.git_cache.get(&enc, false) {
                git_pill = format!(
                    " {}\u{f1d3} {}{} ",
                    fg(gi.badge_color()),
                    gi.badge_text(),
                    fg(FG_SECONDARY)
                );
            }
        }
        let mut right_parts = Vec::new();
        if !git_pill.is_empty() {
            right_parts.push(git_pill);
        }
        right_parts.push(format!("{}{}{}", fg(FG_MUTED), mode_lbl, fg(FG_SECONDARY)));
        if let Some(ref wp) = self.watch_tex_path {
            let nm = wp
                .file_name()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default();
            right_parts.push(format!("{}⟳ {}", fg(ACCENT_AHEAD), truncate_vis(&nm, 16)));
        }
        let sep = format!(" {}·{}{} ", fg(FG_FAINT), RESET, bg(BG_HEADER));
        let right_txt = format!("{} ", right_parts.join(&sep));
        let right_vis = display_width(&right_txt);
        let left_w = total_w.saturating_sub(right_vis + 5).max(10);

        let left = format!(
            "{}{}{} \u{f07c}  {}{}{}",
            bg(BG_HEADER),
            BOLD,
            fg(FG_PRIMARY),
            truncate_vis(&crumb, left_w),
            RESET,
            bg(BG_HEADER)
        );
        let gap = total_w
            .saturating_sub(display_width(&left) + right_vis)
            .max(1);
        format!("{}{}{}{}", left, " ".repeat(gap), right_txt, RESET)
    }

    fn render_sidebar(&mut self, width: usize, height: usize, start_row: usize) -> Vec<String> {
        let mut lines = Vec::new();
        let mut last_section = "";
        let mut row = start_row;
        let cwd_res = fs::canonicalize(&self.cwd).unwrap_or_else(|_| self.cwd.clone());

        for (idx, it) in self.sidebar.iter().enumerate() {
            if lines.len() >= height {
                break;
            }
            if it.section != last_section {
                if !lines.is_empty() {
                    lines.push(" ".repeat(width));
                    row += 1;
                    if lines.len() >= height {
                        break;
                    }
                }
                let hdr = format!(" {}{}{}", fg(FG_FAINT), it.section.to_uppercase(), RESET);
                lines.push(pad_vis(&hdr, width));
                row += 1;
                last_section = it.section;
                if lines.len() >= height {
                    break;
                }
            }

            let active = match (&it.target, &self.active_space) {
                (SidebarTarget::Local(p), ActiveSpace::Local) => {
                    fs::canonicalize(p).map(|cp| cp == cwd_res).unwrap_or(false)
                }
                (SidebarTarget::Drive, ActiveSpace::Drive) => true,
                (SidebarTarget::PythonEnvs, ActiveSpace::PythonEnvs) => true,
                _ => false,
            };
            let sc = if it.shortcut > 0 {
                format!("{} ", it.shortcut)
            } else {
                "  ".to_string()
            };
            let name_w = width.saturating_sub(6).max(4);
            let lbl = truncate_vis(&it.label, name_w);
            let line = if active {
                let txt = format!(
                    " {}{}{} {}{}{}",
                    fg(FG_PRIMARY),
                    BOLD,
                    it.icon,
                    lbl,
                    RESET,
                    bg(BG_SELECTED)
                );
                format!(
                    "{}{}{}{}{}",
                    bg(BG_SELECTED),
                    pad_vis(&txt, width.saturating_sub(2)),
                    fg(FG_FAINT),
                    sc,
                    RESET
                )
            } else {
                let txt = format!(
                    " {}{} {}{}",
                    fg(FG_SECONDARY),
                    it.icon,
                    fg(FG_PRIMARY),
                    lbl
                );
                format!(
                    "{}{}{}{}",
                    pad_vis(&txt, width.saturating_sub(2)),
                    fg(FG_FAINT),
                    sc,
                    RESET
                )
            };
            lines.push(line);
            self.click_regions.push(ClickRegion {
                row,
                col_start: 1,
                col_end: width,
                row_end: row,
                kind: "sidebar",
                index: idx,
            });
            row += 1;
        }

        while lines.len() < height {
            lines.push(" ".repeat(width));
        }
        lines.truncate(height);
        lines
    }

    fn render_cards_pane(
        &mut self,
        width: usize,
        height: usize,
        start_row: usize,
        start_col: usize,
    ) -> Vec<String> {
        let mut lines = Vec::new();
        if self.entries.is_empty() {
            self.grid_cols = 1;
            let msg = if !self.filter_query.is_empty() {
                "Sin coincidencias"
            } else {
                "Carpeta vacía"
            };
            let pad_top = (height / 2).saturating_sub(1).max(1);
            for _ in 0..pad_top {
                lines.push(" ".repeat(width));
            }
            lines.push(pad_vis_align(
                &format!("{}{}{}", fg(FG_MUTED), msg, RESET),
                width,
                "center",
            ));
            while lines.len() < height {
                lines.push(" ".repeat(width));
            }
            lines.truncate(height);
            return lines;
        }

        let min_card_w = 22usize;
        let gap_x = 1usize;
        let usable_w = width.saturating_sub(2).max(min_card_w);
        let cols = ((usable_w + gap_x) / (min_card_w + gap_x)).max(1);
        let card_w = ((usable_w.saturating_sub(gap_x * (cols - 1))) / cols).min(30);
        let card_h = 4usize;
        let row_stride = card_h + 1;
        self.grid_cols = cols;

        let total_rows = self.entries.len().div_ceil(cols);
        let vis_rows = ((height + 1) / row_stride).max(1);
        let sel_row = self.selected_idx / cols;
        if sel_row < self.scroll_row {
            self.scroll_row = sel_row;
        } else if sel_row >= self.scroll_row + vis_rows {
            self.scroll_row = sel_row + 1 - vis_rows;
        }
        self.scroll_row = self.scroll_row.min(total_rows.saturating_sub(vis_rows));

        let inner_w = card_w.saturating_sub(4).max(6);
        let end_gr = (self.scroll_row + vis_rows).min(total_rows);
        for gr in self.scroll_row..end_gr {
            let screen_row = start_row + lines.len();
            if lines.len() + card_h > height {
                break;
            }
            let mut row_buf = [
                " ".to_string(),
                " ".to_string(),
                " ".to_string(),
                " ".to_string(),
            ];
            for gc in 0..cols {
                let idx = gr * cols + gc;
                if gc > 0 {
                    for rb in &mut row_buf {
                        rb.push_str(&" ".repeat(gap_x));
                    }
                }
                if idx >= self.entries.len() {
                    for rb in &mut row_buf {
                        rb.push_str(&" ".repeat(card_w));
                    }
                    continue;
                }
                let entry = &self.entries[idx];
                let selected = idx == self.selected_idx;
                let marked = self.selected_paths.contains(&entry.path);
                let bcol = if selected {
                    BORDER_ACTIVE
                } else {
                    BORDER_SUBTLE
                };
                let fill = bg(if selected { BG_SELECTED } else { BG_CARD });
                let t_fg = fg(FG_PRIMARY);
                let (glyph, gcol) =
                    icon_for_entry(&entry.path, entry.is_dir, entry.is_git, entry.has_tex);
                let (sub_text, sub_col) = self.entry_subtitle(entry);

                let mut top_marks = String::new();
                let mut top_marks_w = 0usize;
                for &(_, t_code) in entry.tags.iter().take(3) {
                    top_marks.push_str(&format!("{}●", fg(tag_color_by_index(t_code))));
                    top_marks_w += 1;
                }
                if marked {
                    top_marks.push_str(&format!("{}◆", fg(ACCENT_AHEAD)));
                    top_marks_w += 1;
                }
                let top_mid = "─".repeat(card_w.saturating_sub(2 + top_marks_w));
                let top = format!(
                    "{}{}╭{}{}{}╮{}",
                    fill,
                    fg(bcol),
                    top_mid,
                    top_marks,
                    fg(bcol),
                    RESET
                );

                let title_max = inner_w.saturating_sub(2).max(2);
                let name_disp = truncate_vis(&entry.name, title_max);
                let title_raw = format!("{} {}", glyph, name_disp);
                let title_pad = inner_w.saturating_sub(display_width(&title_raw));
                let l1_body = format!(
                    "{}{}{}{} {}{}{}{}{}{}",
                    fg(gcol),
                    glyph,
                    RESET,
                    fill,
                    if selected { BOLD } else { "" },
                    t_fg,
                    name_disp,
                    RESET,
                    fill,
                    " ".repeat(title_pad)
                );
                let mid1 = format!(
                    "{}{}│{}{} {} {}│{}",
                    fill,
                    fg(bcol),
                    RESET,
                    fill,
                    l1_body,
                    fg(bcol),
                    RESET
                );

                let sub_disp = truncate_vis(&sub_text, inner_w);
                let sub_pad = inner_w.saturating_sub(display_width(&sub_disp));
                let mid2 = format!(
                    "{}{}│{}{} {}{}{} {}│{}",
                    fill,
                    fg(bcol),
                    RESET,
                    fill,
                    fg(sub_col),
                    sub_disp,
                    " ".repeat(sub_pad),
                    fg(bcol),
                    RESET
                );

                let bot = format!(
                    "{}{}╰{}╯{}",
                    fill,
                    fg(bcol),
                    "─".repeat(card_w.saturating_sub(2)),
                    RESET
                );

                row_buf[0].push_str(&top);
                row_buf[1].push_str(&mid1);
                row_buf[2].push_str(&mid2);
                row_buf[3].push_str(&bot);

                let c_start = start_col + 1 + gc * (card_w + gap_x);
                self.click_regions.push(ClickRegion {
                    row: screen_row,
                    col_start: c_start,
                    col_end: c_start + card_w - 1,
                    row_end: screen_row + 3,
                    kind: "entry",
                    index: idx,
                });
            }

            for r_line in &row_buf {
                lines.push(pad_vis(r_line, width));
            }
            if lines.len() < height && gr + 1 < end_gr {
                lines.push(" ".repeat(width));
            }
        }

        while lines.len() < height {
            lines.push(" ".repeat(width));
        }
        lines.truncate(height);
        lines
    }

    fn render_columns_pane(
        &mut self,
        width: usize,
        height: usize,
        start_row: usize,
        start_col: usize,
    ) -> Vec<String> {
        self.grid_cols = 1;
        let p_w = if width >= 46 {
            ((width as f64 * 0.28) as usize).clamp(14, 26)
        } else {
            0
        };
        let sep = if p_w > 0 { 1 } else { 0 };
        let c_w = width.saturating_sub(p_w + sep).max(12);

        let mut p_lines = Vec::new();
        if p_w > 0 {
            let cur_idx = self.parent_entries.iter().position(|pe| pe.path == self.cwd);
            if let Some(ci) = cur_idx {
                if ci < self.parent_scroll {
                    self.parent_scroll = ci;
                } else if ci >= self.parent_scroll + height {
                    self.parent_scroll = ci + 1 - height;
                }
            }
            for off in 0..height {
                let pi = self.parent_scroll + off;
                if pi >= self.parent_entries.len() {
                    p_lines.push(" ".repeat(p_w));
                    continue;
                }
                let pe = &self.parent_entries[pi];
                let (glyph, gcol) = icon_for_entry(&pe.path, pe.is_dir, pe.is_git, pe.has_tex);
                let nm = truncate_vis(&pe.name, p_w.saturating_sub(4).max(2));
                if Some(pi) == cur_idx {
                    let ln = format!(
                        "{} {}{}{}{} {}{}{}{}{}",
                        bg(BG_CARD_ALT),
                        fg(gcol),
                        glyph,
                        RESET,
                        bg(BG_CARD_ALT),
                        BOLD,
                        fg(FG_PRIMARY),
                        nm,
                        RESET,
                        bg(BG_CARD_ALT)
                    );
                    p_lines.push(format!("{}{}", pad_vis(&ln, p_w), RESET));
                } else {
                    let ln = format!(
                        " {}{} {}{}{}",
                        fg(FG_FAINT),
                        glyph,
                        fg(FG_MUTED),
                        nm,
                        RESET
                    );
                    p_lines.push(pad_vis(&ln, p_w));
                }
                self.click_regions.push(ClickRegion {
                    row: start_row + off,
                    col_start: start_col,
                    col_end: start_col + p_w - 1,
                    row_end: start_row + off,
                    kind: "parent",
                    index: pi,
                });
            }
        }

        let mut c_lines = Vec::new();
        if self.entries.is_empty() {
            let msg = if !self.filter_query.is_empty() {
                "Sin coincidencias"
            } else {
                "Carpeta vacía"
            };
            c_lines.push(pad_vis(
                &format!(" {}{}{}", fg(FG_MUTED), msg, RESET),
                c_w,
            ));
        } else {
            if self.selected_idx < self.scroll_row {
                self.scroll_row = self.selected_idx;
            } else if self.selected_idx >= self.scroll_row + height {
                self.scroll_row = self.selected_idx + 1 - height;
            }
            self.scroll_row = self
                .scroll_row
                .min(self.entries.len().saturating_sub(height));
            let c_start = start_col + p_w + sep;
            for off in 0..height {
                let idx = self.scroll_row + off;
                if idx >= self.entries.len() {
                    c_lines.push(" ".repeat(c_w));
                    continue;
                }
                let e = &self.entries[idx];
                let selected = idx == self.selected_idx;
                let marked = self.selected_paths.contains(&e.path);
                let (glyph, gcol) = icon_for_entry(&e.path, e.is_dir, e.is_git, e.has_tex);
                let (sub_text, sub_col) = self.entry_subtitle(e);
                let badge_w = display_width(&sub_text).min(18);
                let name_w = c_w.saturating_sub(badge_w + 6).max(4);
                let nm = truncate_vis(&e.name, name_w);
                let badge_disp = truncate_vis(&sub_text, badge_w);
                let mk = if marked { "◆" } else { " " };
                let tag_dots = if !e.tags.is_empty() {
                    let mut d = String::new();
                    for &(_, tc) in e.tags.iter().take(3) {
                        d.push_str(&format!("{}●", fg(tag_color_by_index(tc))));
                    }
                    d.push(' ');
                    d
                } else {
                    String::new()
                };
                let fill = if selected {
                    bg(BG_SELECTED)
                } else {
                    String::new()
                };
                let left = format!(
                    "{}{}{}{}{}{}{}{}{}{} {}{}{}{}{}",
                    fill,
                    fg(ACCENT_AHEAD),
                    mk,
                    RESET,
                    fill,
                    fg(gcol),
                    glyph,
                    RESET,
                    fill,
                    "",
                    if selected { BOLD } else { "" },
                    fg(FG_PRIMARY),
                    nm,
                    RESET,
                    fill
                );
                let right = format!("{}{}{} {}", tag_dots, fg(sub_col), badge_disp, RESET);
                let gap = c_w
                    .saturating_sub(display_width(&left) + display_width(&right))
                    .max(1);
                c_lines.push(format!(
                    "{}{}{}{}{}",
                    left,
                    fill,
                    " ".repeat(gap),
                    right,
                    RESET
                ));
                self.click_regions.push(ClickRegion {
                    row: start_row + off,
                    col_start: c_start,
                    col_end: c_start + c_w - 1,
                    row_end: start_row + off,
                    kind: "entry",
                    index: idx,
                });
            }
        }

        while c_lines.len() < height {
            c_lines.push(" ".repeat(c_w));
        }

        if p_w > 0 {
            let mut out = Vec::with_capacity(height);
            let vsep = format!("{}│{}", fg(BORDER_SUBTLE), RESET);
            for i in 0..height {
                out.push(format!("{}{}{}", p_lines[i], vsep, c_lines[i]));
            }
            out
        } else {
            c_lines.truncate(height);
            c_lines
        }
    }

    fn render_drive_pane(
        &mut self,
        width: usize,
        height: usize,
        start_row: usize,
        start_col: usize,
    ) -> Vec<String> {
        let mut lines = Vec::new();
        if let Some(ref note) = self.drive_status_note {
            let pad_top = (height / 3).max(1);
            for _ in 0..pad_top {
                lines.push(" ".repeat(width));
            }
            lines.push(pad_vis_align(
                &format!("{}{}\u{f0c2}  Google Drive (sin montaje local){}", BOLD, fg(FG_PRIMARY), RESET),
                width,
                "center",
            ));
            lines.push(" ".repeat(width));
            lines.push(pad_vis_align(
                &format!("{}{}{}", fg(FG_MUTED), truncate_vis(note, width.saturating_sub(4)), RESET),
                width,
                "center",
            ));
            lines.push(" ".repeat(width));
            lines.push(pad_vis_align(
                &format!("{}Pulsa L para abrir rclone config · r para reintentar{}", fg(ACCENT_AHEAD), RESET),
                width,
                "center",
            ));
            while lines.len() < height {
                lines.push(" ".repeat(width));
            }
            lines.truncate(height);
            return lines;
        }

        let filtered: Vec<DriveEntry> = self.filtered_drive_entries().into_iter().cloned().collect();
        if filtered.is_empty() {
            let msg = if self.drive_loading {
                "Cargando Google Drive…"
            } else if !self.filter_query.is_empty() {
                "Sin coincidencias"
            } else {
                "Carpeta vacía"
            };
            let pad_top = (height / 2).saturating_sub(1).max(1);
            for _ in 0..pad_top {
                lines.push(" ".repeat(width));
            }
            lines.push(pad_vis_align(
                &format!("{}{}{}", fg(FG_MUTED), msg, RESET),
                width,
                "center",
            ));
            while lines.len() < height {
                lines.push(" ".repeat(width));
            }
            lines.truncate(height);
            return lines;
        }

        if self.drive_selected_idx < self.drive_scroll {
            self.drive_scroll = self.drive_selected_idx;
        } else if self.drive_selected_idx >= self.drive_scroll + height {
            self.drive_scroll = self.drive_selected_idx + 1 - height;
        }
        self.drive_scroll = self.drive_scroll.min(filtered.len().saturating_sub(height));

        for off in 0..height {
            let idx = self.drive_scroll + off;
            if idx >= filtered.len() {
                lines.push(" ".repeat(width));
                continue;
            }
            let e = &filtered[idx];
            let sel = idx == self.drive_selected_idx;
            let (glyph, gcol) = icon_for_drive_entry(e);
            let sub = if e.is_dir {
                "Carpeta".to_string()
            } else if is_colab_entry(e) {
                "Colab".to_string()
            } else if e.size > 0 {
                format!("{} · {}", friendly_mime_label(e), format_size(e.size))
            } else {
                friendly_mime_label(e).to_string()
            };
            let sub_w = display_width(&sub).min(24);
            let name_w = width.saturating_sub(sub_w + 7).max(6);
            let nm = truncate_vis(&e.name, name_w);
            let fill = if sel { bg(BG_SELECTED) } else { String::new() };
            let left = format!(
                "{} {}{}{}{} {}{}{}{}{}",
                fill,
                fg(gcol),
                glyph,
                RESET,
                fill,
                if sel { BOLD } else { "" },
                fg(FG_PRIMARY),
                nm,
                RESET,
                fill
            );
            let right = format!("{}{} {}", fg(FG_MUTED), truncate_vis(&sub, sub_w), RESET);
            let gap = width
                .saturating_sub(display_width(&left) + display_width(&right))
                .max(1);
            lines.push(format!("{}{}{}{}{}", left, fill, " ".repeat(gap), right, RESET));
            self.click_regions.push(ClickRegion {
                row: start_row + off,
                col_start: start_col,
                col_end: start_col + width - 1,
                row_end: start_row + off,
                kind: "drive_entry",
                index: idx,
            });
        }
        lines
    }

    fn render_drive_preview(&self, width: usize, height: usize) -> Vec<String> {
        let mut lines = Vec::new();
        let inner_w = width.saturating_sub(2).max(6);
        let Some(e) = self.current_drive_entry() else {
            lines.push(pad_vis(&format!(" {}Sin selección{}", fg(FG_MUTED), RESET), width));
            while lines.len() < height {
                lines.push(" ".repeat(width));
            }
            return lines;
        };
        let (glyph, gcol) = icon_for_drive_entry(&e);
        lines.push(pad_vis(
            &format!(
                " {}{}{} {}{}{}{}",
                fg(gcol),
                glyph,
                RESET,
                BOLD,
                fg(FG_PRIMARY),
                truncate_vis(&e.name, inner_w.saturating_sub(3)),
                RESET
            ),
            width,
        ));
        lines.push(pad_vis(
            &format!(" {}☁ En Google Drive (0 B en disco){}", fg(ACCENT_AHEAD), RESET),
            width,
        ));
        lines.push(format!(
            " {}{}{}",
            fg(BORDER_SUBTLE),
            "─".repeat(inner_w),
            RESET
        ));
        let rows = [
            ("Tipo", friendly_mime_label(&e).to_string()),
            (
                "Tamaño",
                if e.is_dir {
                    "—".into()
                } else if e.size > 0 {
                    format_size(e.size)
                } else {
                    "Google native".into()
                },
            ),
            ("Modificado", format_drive_mod_time(&e.mod_time)),
            (
                "ID",
                if e.id.is_empty() {
                    "—".into()
                } else {
                    truncate_vis(&e.id, inner_w.saturating_sub(12))
                },
            ),
        ];
        for (k, v) in rows {
            lines.push(pad_vis(
                &format!(
                    " {}{}{}{}{}",
                    fg(FG_MUTED),
                    pad_vis(k, 11),
                    fg(FG_PRIMARY),
                    truncate_vis(&v, inner_w.saturating_sub(12)),
                    RESET
                ),
                width,
            ));
        }
        lines.push(" ".repeat(width));
        let action_hint = if is_colab_entry(&e) {
            "Enter / clic: abrir en Google Colab"
        } else if e.is_dir {
            "Enter / clic: entrar a la carpeta"
        } else {
            "Enter / clic: abrir en navegador"
        };
        lines.push(pad_vis(&format!(" {}{}{}", fg(ACCENT_CLEAN), action_hint, RESET), width));
        lines.push(pad_vis(&format!(" {}d: descargar a ~/Downloads{}", fg(FG_MUTED), RESET), width));
        lines.push(pad_vis(&format!(" {}x: enviar a Papelera de Drive{}", fg(FG_MUTED), RESET), width));
        lines.push(pad_vis(&format!(" {}o: abrir carpeta en Drive web{}", fg(FG_MUTED), RESET), width));
        lines.push(pad_vis(&format!(" {}n: abrir NotebookLM (TUI){}", fg(FG_MUTED), RESET), width));
        lines.push(pad_vis(&format!(" {}r: refrescar · L: rclone config{}", fg(FG_MUTED), RESET), width));
        while lines.len() < height {
            lines.push(" ".repeat(width));
        }
        lines.truncate(height);
        lines
    }

    fn render_python_pane(
        &mut self,
        width: usize,
        height: usize,
        start_row: usize,
        start_col: usize,
    ) -> Vec<String> {
        let mut lines = Vec::new();
        let filtered: Vec<PyEnvInfo> = self.filtered_py_envs().into_iter().cloned().collect();
        if filtered.is_empty() {
            let msg = if self.py_loading {
                "Buscando entornos Python…"
            } else if !self.filter_query.is_empty() {
                "Sin coincidencias"
            } else {
                "No se encontraron entornos"
            };
            let pad_top = (height / 2).saturating_sub(1).max(1);
            for _ in 0..pad_top {
                lines.push(" ".repeat(width));
            }
            lines.push(pad_vis_align(
                &format!("{}{}{}", fg(FG_MUTED), msg, RESET),
                width,
                "center",
            ));
            while lines.len() < height {
                lines.push(" ".repeat(width));
            }
            lines.truncate(height);
            return lines;
        }

        if self.py_selected_idx < self.py_scroll {
            self.py_scroll = self.py_selected_idx;
        } else if self.py_selected_idx >= self.py_scroll + height {
            self.py_scroll = self.py_selected_idx + 1 - height;
        }
        self.py_scroll = self.py_scroll.min(filtered.len().saturating_sub(height));

        for off in 0..height {
            let idx = self.py_scroll + off;
            if idx >= filtered.len() {
                lines.push(" ".repeat(width));
                continue;
            }
            let env = &filtered[idx];
            let sel = idx == self.py_selected_idx;
            let badge_col = match env.kind {
                PyEnvKind::ProjectVenv => ACCENT_CLEAN,
                PyEnvKind::Conda => ACCENT_AHEAD,
                PyEnvKind::UvTool => ACCENT_DIRTY,
            };
            let sz_txt = env
                .size_bytes
                .map(format_size)
                .unwrap_or_else(|| "…".into());
            let right_str = format!("{} · {} · {}", env.kind.badge(), env.python_version, sz_txt);
            let right_w = display_width(&right_str).min(30);
            let name_w = width.saturating_sub(right_w + 6).max(6);
            let nm = truncate_vis(&env.name, name_w);
            let fill = if sel { bg(BG_SELECTED) } else { String::new() };
            let left = format!(
                "{} {}\u{e73c}{}{} {}{}{}{}{}",
                fill,
                fg(badge_col),
                RESET,
                fill,
                if sel { BOLD } else { "" },
                fg(FG_PRIMARY),
                nm,
                RESET,
                fill
            );
            let right = format!("{}{} {}", fg(badge_col), truncate_vis(&right_str, right_w), RESET);
            let gap = width
                .saturating_sub(display_width(&left) + display_width(&right))
                .max(1);
            lines.push(format!("{}{}{}{}{}", left, fill, " ".repeat(gap), right, RESET));
            self.click_regions.push(ClickRegion {
                row: start_row + off,
                col_start: start_col,
                col_end: start_col + width - 1,
                row_end: start_row + off,
                kind: "py_env",
                index: idx,
            });
        }
        lines
    }

    fn render_python_preview(&self, width: usize, height: usize) -> Vec<String> {
        let mut lines = Vec::new();
        let inner_w = width.saturating_sub(2).max(6);
        let Some(env) = self.current_py_env() else {
            lines.push(pad_vis(&format!(" {}Sin selección{}", fg(FG_MUTED), RESET), width));
            while lines.len() < height {
                lines.push(" ".repeat(width));
            }
            return lines;
        };
        lines.push(pad_vis(
            &format!(
                " {}\u{e73c}{} {}{}{}{}",
                fg(ACCENT_AHEAD),
                RESET,
                BOLD,
                fg(FG_PRIMARY),
                truncate_vis(&env.name, inner_w.saturating_sub(3)),
                RESET
            ),
            width,
        ));
        lines.push(pad_vis(
            &format!(" {}{} · Python {}{}", fg(FG_MUTED), env.kind.badge(), env.python_version, RESET),
            width,
        ));
        lines.push(format!(
            " {}{}{}",
            fg(BORDER_SUBTLE),
            "─".repeat(inner_w),
            RESET
        ));
        let sz = env
            .size_bytes
            .map(format_size)
            .unwrap_or_else(|| "calculando…".into());
        lines.push(pad_vis(
            &format!(" {}Peso:   {}{}{}", fg(FG_MUTED), fg(FG_PRIMARY), sz, RESET),
            width,
        ));
        lines.push(pad_vis(
            &format!(
                " {}Ruta:   {}{}{}",
                fg(FG_MUTED),
                fg(FG_PRIMARY),
                truncate_vis(&shorten_home(&env.path), inner_w.saturating_sub(9)),
                RESET
            ),
            width,
        ));
        if let Some(ref proj) = env.project_dir {
            lines.push(pad_vis(
                &format!(
                    " {}Proy.:  {}{}{}",
                    fg(FG_MUTED),
                    fg(FG_PRIMARY),
                    truncate_vis(&shorten_home(proj), inner_w.saturating_sub(9)),
                    RESET
                ),
                width,
            ));
        }
        lines.push(" ".repeat(width));
        lines.push(pad_vis(
            &format!(" {}PAQUETES{}", fg(FG_FAINT), RESET),
            width,
        ));
        if let Some(pkgs) = self.py_packages_cache.get(&env.path) {
            if pkgs.is_empty() {
                lines.push(pad_vis(&format!(" {}(sin paquetes o sin pip){}", fg(FG_MUTED), RESET), width));
            } else {
                let avail = height.saturating_sub(lines.len() + 4).max(3);
                for (name, ver) in pkgs.iter().take(avail) {
                    let row_s = format!(
                        " {} {}{}{}",
                        truncate_vis(name, inner_w.saturating_sub(13)),
                        fg(FG_FAINT),
                        truncate_vis(ver, 11),
                        RESET
                    );
                    lines.push(pad_vis(&format!(" {}{}", fg(FG_SECONDARY), row_s), width));
                }
                if pkgs.len() > avail {
                    lines.push(pad_vis(
                        &format!(" {}… y {} más{}", fg(FG_FAINT), pkgs.len() - avail, RESET),
                        width,
                    ));
                }
            }
        } else {
            lines.push(pad_vis(&format!(" {}Cargando paquetes…{}", fg(FG_FAINT), RESET), width));
        }
        while lines.len() + 3 < height {
            lines.push(" ".repeat(width));
        }
        lines.push(format!(
            " {}{}{}",
            fg(BORDER_SUBTLE),
            "─".repeat(inner_w),
            RESET
        ));
        lines.push(pad_vis(
            &format!(" {}Enter: Kitty · a: nuevo · i: pip{}", fg(FG_MUTED), RESET),
            width,
        ));
        lines.push(pad_vis(
            &format!(" {}x: borrar · c: cachés · r: ref.{}", fg(FG_MUTED), RESET),
            width,
        ));
        while lines.len() < height {
            lines.push(" ".repeat(width));
        }
        lines.truncate(height);
        lines
    }

    fn render_preview_pane(
        &mut self,
        width: usize,
        height: usize,
        start_row: usize,
        start_col: usize,
    ) -> Vec<String> {
        self.last_image_box = None;
        let mut lines = Vec::new();
        let inner_w = width.saturating_sub(2).max(6);
        if inner_w != self.last_preview_w {
            self.last_preview_w = inner_w;
            self.last_preview_poll = Instant::now() - Duration::from_secs(1);
        }

        let Some(entry) = self.current_entry().cloned() else {
            lines.push(pad_vis(
                &format!(" {}Sin selección{}", fg(FG_MUTED), RESET),
                width,
            ));
            while lines.len() < height {
                lines.push(" ".repeat(width));
            }
            return lines;
        };

        let (glyph, gcol) =
            icon_for_entry(&entry.path, entry.is_dir, entry.is_git, entry.has_tex);
        let title = format!(
            " {}{}{} {}{}{}{}",
            fg(gcol),
            glyph,
            RESET,
            BOLD,
            fg(FG_PRIMARY),
            truncate_vis(&entry.name, inner_w.saturating_sub(3).max(4)),
            RESET
        );
        lines.push(pad_vis(&title, width));

        let mut meta_parts = Vec::new();
        if entry.is_dir {
            meta_parts.push(if entry.is_git {
                "Carpeta Git".to_string()
            } else {
                "Carpeta".to_string()
            });
        } else {
            meta_parts.push(format_size(entry.size));
            meta_parts.push(format_mtime(entry.mtime));
        }
        if self.preview.is_pdf && self.preview.pdf_pages >= 1 {
            meta_parts.push(format!(
                "Pág {}/{}",
                self.preview.pdf_page, self.preview.pdf_pages
            ));
        }
        if is_tex_ext(&entry.ext()) {
            let mode = if self.tex_preview_mode == "pdf" {
                "PDF"
            } else {
                "TeX"
            };
            meta_parts.push(format!("Vista: {}", mode));
        } else if is_md_ext(&entry.ext()) {
            let mode = if self.md_preview_mode == "render" {
                "Render"
            } else {
                "MD"
            };
            meta_parts.push(format!("Vista: {}", mode));
            let est_rows = height.saturating_sub(4).max(1);
            if self.preview.lines.len() > est_rows {
                let start = self.preview_scroll.min(self.preview.lines.len().saturating_sub(1)) + 1;
                let end = (start + est_rows - 1).min(self.preview.lines.len());
                meta_parts.push(format!("Lín {}-{}/{}", start, end, self.preview.lines.len()));
            }
        }
        if !entry.tags.is_empty() {
            let joined: Vec<&str> = entry.tags.iter().take(3).map(|(n, _)| n.as_str()).collect();
            meta_parts.push(joined.join(", "));
        }
        let meta_line = format!(
            " {}{}{}",
            fg(FG_MUTED),
            truncate_vis(&meta_parts.join(" · "), inner_w),
            RESET
        );
        lines.push(pad_vis(&meta_line, width));
        lines.push(format!(
            " {}{}{}",
            fg(BORDER_SUBTLE),
            "─".repeat(width.saturating_sub(2).max(1)),
            RESET
        ));

        let body_rows = height.saturating_sub(lines.len()).max(1);
        self.last_preview_rows = body_rows;
        if let Some(ref img_path) = self.preview.image_path {
            if in_kitty() && self.modal.is_none() && body_rows >= 4 {
                let box_row = start_row + lines.len();
                let box_col = start_col + 1;
                let hint_rows = if body_rows >= 6 { 1 } else { 0 };
                let img_rows = body_rows - hint_rows;
                self.last_image_box = Some((box_row, box_col, inner_w, img_rows, img_path.clone()));
                for _ in 0..img_rows {
                    lines.push(" ".repeat(width));
                }
                if hint_rows > 0 {
                    let hint = if is_tex_ext(&entry.ext()) {
                        "[: Ant  ]: Sig  Tab: .tex  Enter: abrir"
                    } else if self.preview.is_pdf {
                        "[: Ant  ]: Sig  Enter: Skim"
                    } else if is_audio_ext(&entry.ext()) {
                        "Enter: reproducir en Sequoia Orb"
                    } else {
                        "Espacio: Quick Look  Enter: abrir"
                    };
                    lines.push(pad_vis_align(
                        &format!("{}{}{}", fg(FG_FAINT), hint, RESET),
                        width,
                        "center",
                    ));
                }
            } else {
                for ln in self.preview.lines.iter().take(body_rows) {
                    lines.push(format!(" {} ", pad_vis(ln, inner_w)));
                }
            }
        } else {
            let is_md = is_md_ext(&entry.ext());
            let hint_rows = if is_md && body_rows >= 6 { 1 } else { 0 };
            let text_rows = body_rows - hint_rows;
            let max_scroll = self.preview.lines.len().saturating_sub(text_rows);
            let scroll = self.preview_scroll.min(max_scroll);
            for ln in self.preview.lines.iter().skip(scroll).take(text_rows) {
                lines.push(format!(" {} ", pad_vis(ln, inner_w)));
            }
            if hint_rows > 0 {
                while lines.len() < height - 1 {
                    lines.push(" ".repeat(width));
                }
                let hint = if self.md_preview_mode == "render" {
                    "[: Subir  ]: Bajar  Tab: .md  e: nvim"
                } else {
                    "[: Subir  ]: Bajar  Tab: render  e: nvim"
                };
                lines.push(pad_vis_align(
                    &format!("{}{}{}", fg(FG_FAINT), hint, RESET),
                    width,
                    "center",
                ));
            }
        }

        while lines.len() < height {
            lines.push(" ".repeat(width));
        }
        lines.truncate(height);
        lines
    }

    fn render_status_bar(&mut self, total_w: usize) -> String {
        if self.filter_active {
            let left = format!(
                " {}{}Filtro:{}{} {}{}▏{}{}",
                fg(ACCENT_AHEAD),
                BOLD,
                RESET,
                bg(BG_HEADER),
                fg(FG_PRIMARY),
                self.filter_query,
                RESET,
                bg(BG_HEADER)
            );
            let right = format!("{}Enter: aplicar · Esc: limpiar {}", fg(FG_MUTED), RESET);
            let gap = total_w
                .saturating_sub(display_width(&left) + display_width(&right))
                .max(1);
            return format!(
                "{}{}{}{}{}",
                bg(BG_HEADER),
                left,
                " ".repeat(gap),
                right,
                RESET
            );
        }

        if !self.busy_msg.is_empty() {
            let left = format!(
                " {}⟳ {}{}",
                fg(ACCENT_AHEAD),
                truncate_vis(&self.busy_msg, total_w.saturating_sub(4)),
                RESET
            );
            return format!("{}{}{}", bg(BG_HEADER), pad_vis(&left, total_w), RESET);
        }

        let left = if !self.status_msg.is_empty()
            && self
                .status_until
                .map(|u| Instant::now() < u)
                .unwrap_or(false)
        {
            format!(
                " {}{}{}{}",
                fg(self.status_color),
                truncate_vis(&self.status_msg, total_w.saturating_sub(18)),
                RESET,
                bg(BG_HEADER)
            )
        } else {
            self.status_msg.clear();
            let mut count_lbl = format!("{} elem.", self.entries.len());
            if !self.selected_paths.is_empty() {
                count_lbl.push_str(&format!(" · {} sel.", self.selected_paths.len()));
            }
            if !self.filter_query.is_empty() {
                count_lbl.push_str(&format!(" · /{}", self.filter_query));
            }
            format!(" {}{}{}{}", fg(FG_MUTED), count_lbl, RESET, bg(BG_HEADER))
        };

        let hints = if self.active_space == ActiveSpace::Drive {
            "Enter:abrir  d:bajar  x:papelera  o:web  n:NotebookLM  r:refrescar  q:salir"
        } else if self.active_space == ActiveSpace::PythonEnvs {
            "Enter:Kitty  a:nuevo  i:instalar  x:borrar  c:cachés  r:refrescar  q:salir"
        } else if total_w < 68 {
            "a A P l ? q"
        } else if total_w < 96 {
            "a:menú  A:AirDrop  P:push  l:tex  ?:ayuda  q:salir"
        } else {
            "a:acciones  A:AirDrop  e:nvim  P:push  l:LaTeX  ?:ayuda  q:salir"
        };
        let right = format!("{}{} {}", fg(FG_SECONDARY), hints, RESET);
        let gap = total_w
            .saturating_sub(display_width(&left) + display_width(&right))
            .max(1);
        format!(
            "{}{}{}{}{}",
            bg(BG_HEADER),
            left,
            " ".repeat(gap),
            right,
            RESET
        )
    }

    fn overlay_modal(&self, grid_lines: Vec<String>, total_w: usize, total_h: usize) -> Vec<String> {
        let Some(ref m) = self.modal else {
            return grid_lines;
        };
        let max_w = if m.kind == ModalKind::Help { 68 } else { 62 };
        let box_w = total_w.saturating_sub(4).min(max_w);
        if box_w < 26 {
            return grid_lines;
        }
        let inner_w = box_w - 4;
        let mut body: Vec<String> = Vec::new();

        match m.kind {
            ModalKind::Help => {
                let rows = [
                    ("Navegación", "h/j/k/l · Flechas · 1-9 favoritos · Backspace subir"),
                    ("Vistas", "v Tarjetas ↔ 3 Columnas · b barra · p preview · . ocultos"),
                    ("Acciones", "a o Clic der. Menú · A AirDrop · S Compartir · I Imprimir · w Abrir con"),
                    ("macOS", "T Etiquetas · i Info · C Copiar Cmd+V · Z Zip · D Dup · K Alias"),
                    ("Git", "P Commit & Push · u Pull · g LazyGit"),
                    ("LaTeX / PDF", "l Compilar .tex · L Watch · Tab PDF/.tex · [/] pág."),
                    ("Markdown", "Render en vivo · Tab Render/.md · [/] scroll"),
                    ("Archivos", "Enter abrir · e Neovim · Espacio QuickLook · O Finder"),
                    ("Edición", "n nuevo · r renombrar · d papelera · y/x/c copiar/pegar"),
                    ("Búsqueda", "/ filtro vivo · f buscar (fd+fzf) · z saltar (zoxide)"),
                    ("Otros", "s ordenar · Y copiar ruta · t shell aquí · q salir"),
                ];
                for (k, v) in rows {
                    body.push(format!(
                        "{}{}{}{}{}{}{}",
                        BOLD,
                        fg(ACCENT_AHEAD),
                        pad_vis(k, 13),
                        RESET,
                        bg(BG_MODAL),
                        fg(FG_PRIMARY),
                        v
                    ));
                }
                body.push(String::new());
                body.push(format!("{}Esc / Enter / ? para cerrar{}", fg(FG_MUTED), RESET));
            }
            ModalKind::Actions | ModalKind::OpenWith | ModalKind::Print => {
                if m.loading && m.kind == ModalKind::Print && m.menu_items.is_empty() {
                    body.push(format!("{}Buscando impresoras disponibles…{}", fg(FG_FAINT), RESET));
                } else if m.loading && m.menu_items.len() <= 1 {
                    body.push(format!("{}Buscando apps compatibles…{}", fg(FG_FAINT), RESET));
                }
                for (i, (k_hint, lbl, _)) in m.menu_items.iter().enumerate() {
                    let sel = i == m.menu_idx;
                    let fill_m = bg(if sel { BG_SELECTED } else { BG_MODAL });
                    let row_txt = format!(
                        "{} {}{}{}{} {}{}{}{}{}",
                        fill_m,
                        fg(ACCENT_AHEAD),
                        pad_vis(k_hint, 2),
                        RESET,
                        fill_m,
                        if sel { BOLD } else { "" },
                        fg(FG_PRIMARY),
                        truncate_vis(lbl, inner_w.saturating_sub(6)),
                        RESET,
                        fill_m
                    );
                    body.push(format!("{}{}", pad_vis(&row_txt, inner_w), RESET));
                }
                body.push(String::new());
                body.push(format!(
                    "{}j/k mover · Enter ejecutar · Esc cerrar{}",
                    fg(FG_MUTED),
                    RESET
                ));
            }
            ModalKind::Tags => {
                let ref_tags = m
                    .targets
                    .first()
                    .map(|p| read_finder_tags(p))
                    .unwrap_or_default();
                let active_codes: HashSet<i32> = ref_tags.iter().map(|&(_, c)| c).collect();
                let active_names: HashSet<String> =
                    ref_tags.iter().map(|(n, _)| n.to_lowercase()).collect();
                for (i, &(t_name, t_code, t_hex)) in FINDER_TAGS.iter().enumerate() {
                    let sel = i == m.menu_idx;
                    let on = active_codes.contains(&t_code)
                        || active_names.contains(&t_name.to_lowercase());
                    let fill_m = bg(if sel { BG_SELECTED } else { BG_MODAL });
                    let chk = if on { "✓" } else { " " };
                    let line_t = format!(
                        "{} {}{}{}{}  {}●{}{}  {}{}{}{}{} {}{}{}{}",
                        fill_m,
                        fg(FG_MUTED),
                        i + 1,
                        RESET,
                        fill_m,
                        fg(t_hex),
                        RESET,
                        fill_m,
                        if on || sel { BOLD } else { "" },
                        fg(FG_PRIMARY),
                        pad_vis(t_name, 14),
                        RESET,
                        fill_m,
                        fg(ACCENT_CLEAN),
                        chk,
                        RESET,
                        fill_m
                    );
                    body.push(format!("{}{}", pad_vis(&line_t, inner_w), RESET));
                }
                body.push(String::new());
                body.push(format!(
                    "{}1–7 o Espacio: alternar · 0: limpiar · Esc/Enter: listo{}",
                    fg(FG_MUTED),
                    RESET
                ));
            }
            ModalKind::Info => {
                for (k, v) in &m.info_rows {
                    let val_col = if v == "calculando…" {
                        FG_FAINT
                    } else {
                        FG_PRIMARY
                    };
                    body.push(format!(
                        "{}{}{}{}{}{}{}",
                        BOLD,
                        fg(FG_MUTED),
                        pad_vis(k, 12),
                        RESET,
                        bg(BG_MODAL),
                        fg(val_col),
                        truncate_vis(v, inner_w.saturating_sub(12))
                    ));
                }
                body.push(String::new());
                body.push(format!("{}Esc / Enter / i para cerrar{}", fg(FG_MUTED), RESET));
            }
            ModalKind::Trash => {
                let count = m.targets.len();
                if count == 1 {
                    let nm = m.targets[0]
                        .file_name()
                        .map(|s| s.to_string_lossy().into_owned())
                        .unwrap_or_default();
                    body.push(format!(
                        "{}¿Enviar a la Papelera de macOS?{}",
                        fg(FG_PRIMARY),
                        RESET
                    ));
                    body.push(format!(
                        "{}{}{}{}",
                        BOLD,
                        fg(ACCENT_ERR),
                        truncate_vis(&nm, inner_w),
                        RESET
                    ));
                } else {
                    body.push(format!(
                        "{}¿Enviar {} elementos a la Papelera?{}",
                        fg(FG_PRIMARY),
                        count,
                        RESET
                    ));
                    for t in m.targets.iter().take(4) {
                        let nm = t
                            .file_name()
                            .map(|s| s.to_string_lossy().into_owned())
                            .unwrap_or_default();
                        body.push(format!(
                            "{}• {}{}",
                            fg(FG_SECONDARY),
                            truncate_vis(&nm, inner_w.saturating_sub(2)),
                            RESET
                        ));
                    }
                }
                body.push(String::new());
                body.push(format!(
                    "{}Enter / y: confirmar · Esc / n: cancelar{}",
                    fg(FG_MUTED),
                    RESET
                ));
            }
            ModalKind::GitPush => {
                if let Some(ref gi) = m.git_info {
                    let rem = if gi.remote.is_empty() {
                        String::new()
                    } else {
                        format!(" → {}", gi.remote)
                    };
                    body.push(format!(
                        "{}\u{f1d3} {}{}{}",
                        fg(ACCENT_AHEAD),
                        gi.branch,
                        rem,
                        RESET
                    ));
                    if !gi.short_status.is_empty() {
                        body.push(format!("{}Cambios ({}):{}", fg(FG_MUTED), gi.dirty, RESET));
                        for st_ln in gi.short_status.iter().take(6) {
                            body.push(format!(
                                "{}  {}{}",
                                fg(ACCENT_DIRTY),
                                truncate_vis(st_ln, inner_w.saturating_sub(2)),
                                RESET
                            ));
                        }
                        if gi.short_status.len() > 6 {
                            body.push(format!(
                                "{}  … y {} más{}",
                                fg(FG_FAINT),
                                gi.short_status.len() - 6,
                                RESET
                            ));
                        }
                    } else if gi.ahead > 0 {
                        body.push(format!(
                            "{}Árbol limpio · {} commit(s) listos para subir.{}",
                            fg(ACCENT_CLEAN),
                            gi.ahead,
                            RESET
                        ));
                    }
                }
                body.push(String::new());
                if m.prompt_only {
                    body.push(format!(
                        "{}Enter / y: ejecutar git push · Esc: cancelar{}",
                        fg(FG_PRIMARY),
                        RESET
                    ));
                } else {
                    body.push(format!("{}Mensaje de commit:{}", fg(FG_SECONDARY), RESET));
                    let bidx = char_to_byte_idx(&m.input_text, m.cursor);
                    let inp = format!("{}▏{}", &m.input_text[..bidx], &m.input_text[bidx..]);
                    body.push(format!(
                        "{} {}{} {}{}",
                        bg(BG_SELECTED),
                        fg(FG_PRIMARY),
                        pad_vis(&inp, inner_w.saturating_sub(2)),
                        RESET,
                        bg(BG_MODAL)
                    ));
                    body.push(String::new());
                    body.push(format!(
                        "{}Enter: git add -A + commit + push · Esc: cancelar{}",
                        fg(FG_MUTED),
                        RESET
                    ));
                }
            }
            ModalKind::DriveTrashConfirm => {
                body.push(format!(
                    "{}¿Enviar a la Papelera de Google Drive? (recuperable 30 días){}",
                    fg(FG_PRIMARY),
                    RESET
                ));
                body.push(format!(
                    "{}{}{}{}",
                    BOLD,
                    fg(ACCENT_ERR),
                    truncate_vis(&m.input_text, inner_w),
                    RESET
                ));
                body.push(String::new());
                body.push(format!(
                    "{}Enter / y: confirmar · Esc / n: cancelar{}",
                    fg(FG_MUTED),
                    RESET
                ));
            }
            ModalKind::PyRemoveConfirm => {
                body.push(format!(
                    "{}¿Eliminar entorno Python?{}",
                    fg(FG_PRIMARY),
                    RESET
                ));
                body.push(format!(
                    "{}{}{}{}",
                    BOLD,
                    fg(ACCENT_ERR),
                    truncate_vis(&m.input_text, inner_w),
                    RESET
                ));
                body.push(String::new());
                body.push(format!(
                    "{}Enter / y: confirmar · Esc / n: cancelar{}",
                    fg(FG_MUTED),
                    RESET
                ));
            }
            ModalKind::PyCreate => {
                body.push(format!(
                    "{}Ej: 3.12 (uv .venv aquí) o conda:<nombre>:<ver>{}",
                    fg(FG_SECONDARY),
                    RESET
                ));
                let bidx = char_to_byte_idx(&m.input_text, m.cursor);
                let inp = format!("{}▏{}", &m.input_text[..bidx], &m.input_text[bidx..]);
                body.push(format!(
                    "{} {}{} {}{}",
                    bg(BG_SELECTED),
                    fg(FG_PRIMARY),
                    pad_vis(&inp, inner_w.saturating_sub(2)),
                    RESET,
                    bg(BG_MODAL)
                ));
                body.push(String::new());
                body.push(format!(
                    "{}Vacío = uv venv por defecto · Enter: crear · Esc: cancelar{}",
                    fg(FG_MUTED),
                    RESET
                ));
            }
            ModalKind::PyInstall => {
                body.push(format!(
                    "{}Paquete(s) a instalar con uv pip:{}",
                    fg(FG_SECONDARY),
                    RESET
                ));
                let bidx = char_to_byte_idx(&m.input_text, m.cursor);
                let inp = format!("{}▏{}", &m.input_text[..bidx], &m.input_text[bidx..]);
                body.push(format!(
                    "{} {}{} {}{}",
                    bg(BG_SELECTED),
                    fg(FG_PRIMARY),
                    pad_vis(&inp, inner_w.saturating_sub(2)),
                    RESET,
                    bg(BG_MODAL)
                ));
                body.push(String::new());
                body.push(format!(
                    "{}Ej: numpy sympy matplotlib · Enter: instalar · Esc: cancelar{}",
                    fg(FG_MUTED),
                    RESET
                ));
            }
            ModalKind::New | ModalKind::Rename => {
                let lbl = if m.kind == ModalKind::New {
                    "Nombre:"
                } else {
                    "Nuevo nombre:"
                };
                body.push(format!("{}{}{}", fg(FG_SECONDARY), lbl, RESET));
                let bidx = char_to_byte_idx(&m.input_text, m.cursor);
                let inp = format!("{}▏{}", &m.input_text[..bidx], &m.input_text[bidx..]);
                body.push(format!(
                    "{} {}{} {}{}",
                    bg(BG_SELECTED),
                    fg(FG_PRIMARY),
                    pad_vis(&inp, inner_w.saturating_sub(2)),
                    RESET,
                    bg(BG_MODAL)
                ));
                body.push(String::new());
                body.push(format!(
                    "{}Enter: confirmar · Esc: cancelar{}",
                    fg(FG_MUTED),
                    RESET
                ));
            }
        }

        let mut box_lines = Vec::new();
        let title_str = truncate_vis(&m.title, inner_w);
        box_lines.push(format!(
            "{}{}╭{}╮{}",
            bg(BG_MODAL),
            fg(BORDER_ACTIVE),
            "─".repeat(box_w - 2),
            RESET
        ));
        box_lines.push(format!(
            "{}{}│{}{} {}{}{}{}{} {}│{}",
            bg(BG_MODAL),
            fg(BORDER_ACTIVE),
            RESET,
            bg(BG_MODAL),
            BOLD,
            fg(FG_PRIMARY),
            pad_vis(&title_str, inner_w),
            RESET,
            bg(BG_MODAL),
            fg(BORDER_ACTIVE),
            RESET
        ));
        box_lines.push(format!(
            "{}{}├{}┤{}",
            bg(BG_MODAL),
            fg(BORDER_SUBTLE),
            "─".repeat(box_w - 2),
            RESET
        ));
        for b in &body {
            box_lines.push(format!(
                "{}{}│{}{} {}{}{} {}│{}",
                bg(BG_MODAL),
                fg(BORDER_ACTIVE),
                RESET,
                bg(BG_MODAL),
                pad_vis(b, inner_w),
                RESET,
                bg(BG_MODAL),
                fg(BORDER_ACTIVE),
                RESET
            ));
        }
        box_lines.push(format!(
            "{}{}╰{}╯{}",
            bg(BG_MODAL),
            fg(BORDER_ACTIVE),
            "─".repeat(box_w - 2),
            RESET
        ));

        let box_h = box_lines.len();
        let top_r = total_h.saturating_sub(box_h) / 2;
        let top_r = top_r.max(1);
        let left_c = total_w.saturating_sub(box_w) / 2;
        let mut out = grid_lines;
        for (i, bl) in box_lines.into_iter().enumerate() {
            let r = top_r + i;
            if r < out.len() {
                out[r].push_str(&format!("\x1b[{};{}H{}", r + 1, left_c + 1, bl));
            }
        }
        out
    }

    pub fn render_frame_to_str(&mut self, total_w: usize, total_h: usize) -> String {
        self.click_regions.clear();
        let body_h = total_h.saturating_sub(2).max(4);
        let (sb_w, center_w, pv_w) = self.pane_widths(total_w);

        let header = self.render_header(total_w);
        let footer = self.render_status_bar(total_w);

        let start_row = 2usize;
        let sb_lines = if sb_w > 0 {
            self.render_sidebar(sb_w, body_h, start_row)
        } else {
            Vec::new()
        };
        let center_start_col = sb_w + if sb_w > 0 { 2 } else { 1 };
        let center_lines = match self.active_space {
            ActiveSpace::Drive => self.render_drive_pane(center_w, body_h, start_row, center_start_col),
            ActiveSpace::PythonEnvs => {
                self.render_python_pane(center_w, body_h, start_row, center_start_col)
            }
            ActiveSpace::Local => {
                if self.view_mode == "cards" {
                    self.render_cards_pane(center_w, body_h, start_row, center_start_col)
                } else {
                    self.render_columns_pane(center_w, body_h, start_row, center_start_col)
                }
            }
        };
        let pv_start_col = center_start_col + center_w + if pv_w > 0 { 1 } else { 0 };
        let pv_lines = if pv_w > 0 {
            match self.active_space {
                ActiveSpace::Drive => self.render_drive_preview(pv_w, body_h),
                ActiveSpace::PythonEnvs => self.render_python_preview(pv_w, body_h),
                ActiveSpace::Local => self.render_preview_pane(pv_w, body_h, start_row, pv_start_col),
            }
        } else {
            Vec::new()
        };

        let mut rows = Vec::with_capacity(body_h + 2);
        rows.push(header);
        let vsep = format!("{}│{}", fg(BORDER_SUBTLE), RESET);
        for i in 0..body_h {
            let mut line = String::from(DEFAULT_BG);
            if sb_w > 0 {
                line.push_str(&sb_lines[i]);
                line.push_str(&vsep);
            }
            line.push_str(&center_lines[i]);
            if pv_w > 0 {
                line.push_str(&vsep);
                line.push_str(&pv_lines[i]);
            }
            line.push_str(RESET);
            rows.push(line);
        }
        rows.push(footer);

        if self.modal.is_some() {
            rows = self.overlay_modal(rows, total_w, total_h);
        }

        let mut buf = String::with_capacity(total_w * total_h * 4);
        buf.push_str("\x1b[?2026h\x1b[H");
        if self.kitty_has_image {
            buf.push_str(kitty_clear_seq());
            self.kitty_has_image = false;
        }
        for (r_idx, line) in rows.iter().enumerate() {
            buf.push_str(&format!("\x1b[{};1H\x1b[2K{}", r_idx + 1, line));
        }

        if let Some((b_row, b_col, b_cols, b_rows, ref img_path)) = self.last_image_box {
            if self.modal.is_none() && !self.headless {
                let (cw, ch) = get_cell_pixel_size();
                let seq = kitty_place_seq(
                    img_path,
                    KittyBox {
                        row: b_row,
                        col: b_col,
                        cols: b_cols,
                        rows: b_rows,
                        cell_w: cw,
                        cell_h: ch,
                    },
                    1,
                );
                if !seq.is_empty() {
                    buf.push_str(&seq);
                    self.kitty_has_image = true;
                }
            }
        }
        buf.push_str("\x1b[?2026l");
        buf
    }

    // ── Input byte parser ───────────────────────────────────────────────────
    fn parse_input_events(data: &[u8]) -> Vec<InputEvent> {
        let mut events = Vec::new();
        let mut i = 0usize;
        let n = data.len();
        while i < n {
            let b = data[i];
            if b == 0x1b {
                if i + 1 == n {
                    events.push(InputEvent::Key("ESC".into()));
                    i += 1;
                    continue;
                }
                // SGR Mouse: \x1b[<btn;col;row[Mm]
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
                let csi_map: &[(&[u8], &str)] = &[
                    (b"\x1b[A", "UP"),
                    (b"\x1b[B", "DOWN"),
                    (b"\x1b[C", "RIGHT"),
                    (b"\x1b[D", "LEFT"),
                    (b"\x1bOA", "UP"),
                    (b"\x1bOB", "DOWN"),
                    (b"\x1bOC", "RIGHT"),
                    (b"\x1bOD", "LEFT"),
                    (b"\x1b[H", "HOME"),
                    (b"\x1b[F", "END"),
                    (b"\x1b[1~", "HOME"),
                    (b"\x1b[4~", "END"),
                    (b"\x1b[5~", "PGUP"),
                    (b"\x1b[6~", "PGDN"),
                    (b"\x1b[3~", "DELETE"),
                    (b"\x1b[Z", "SHIFT_TAB"),
                ];
                let mut matched = false;
                for &(seq, name) in csi_map {
                    if data[i..].starts_with(seq) {
                        events.push(InputEvent::Key(name.into()));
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
                events.push(InputEvent::Key("ESC".into()));
                i += 1;
                continue;
            }
            match b {
                0x0d | 0x0a => {
                    events.push(InputEvent::Key("ENTER".into()));
                    i += 1;
                }
                0x7f | 0x08 => {
                    events.push(InputEvent::Key("BACKSPACE".into()));
                    i += 1;
                }
                0x09 => {
                    events.push(InputEvent::Key("TAB".into()));
                    i += 1;
                }
                0x03 => {
                    events.push(InputEvent::Key("CTRL_C".into()));
                    i += 1;
                }
                0x20 => {
                    events.push(InputEvent::Key("SPACE".into()));
                    i += 1;
                }
                0..=0x7f => {
                    events.push(InputEvent::Key((b as char).to_string()));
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
        let old_attrs = set_raw_mode(fd);
        self.orig_termios = old_attrs;
        let resized = Arc::new(AtomicBool::new(false));
        let _ = signal_hook::flag::register(signal_hook::consts::SIGWINCH, Arc::clone(&resized));

        let mut stdout = io::stdout();
        let _ = write!(stdout, "\x1b[?1049h\x1b[?25l\x1b[?1000h\x1b[?1006h");
        let _ = stdout.flush();

        let mut buf = [0u8; 4096];
        let mut wake_buf = [0u8; 256];

        while self.running {
            self.drain_bg_events();
            self.poll_latex_watch();
            self.poll_live_preview();
            if resized.swap(false, Ordering::Relaxed) {
                self.dirty_render = true;
            }
            if !self.status_msg.is_empty()
                && self
                    .status_until
                    .map(|u| Instant::now() >= u)
                    .unwrap_or(true)
            {
                self.dirty_render = true;
            }

            if self.dirty_render {
                let (cols, rows) = get_terminal_size();
                let frame = self.render_frame_to_str(cols, rows);
                let _ = stdout.write_all(frame.as_bytes());
                let _ = stdout.flush();
                self.dirty_render = false;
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
                tv_usec: 150_000,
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
                let err = io::Error::last_os_error();
                if err.raw_os_error() == Some(libc::EINTR) {
                    continue;
                }
                break;
            }
            if self.wake_r >= 0 && unsafe { libc::FD_ISSET(self.wake_r, &rfds) } {
                unsafe {
                    libc::read(
                        self.wake_r,
                        wake_buf.as_mut_ptr() as *mut libc::c_void,
                        wake_buf.len(),
                    );
                }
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

        let _ = write!(
            stdout,
            "{}\x1b[?1006l\x1b[?1000l\x1b[?25h\x1b[?1049l",
            kitty_clear_seq()
        );
        let _ = stdout.flush();
        if let Some(old) = old_attrs {
            restore_term(fd, &old);
        }
        if self.wake_r >= 0 {
            unsafe { libc::close(self.wake_r) };
        }
        if self.wake_w >= 0 {
            unsafe { libc::close(self.wake_w) };
        }
        if let Some(ref cf) = self.cwd_file {
            if let Some(p) = cf.parent() {
                let _ = fs::create_dir_all(p);
            }
            let _ = fs::write(cf, format!("{}\n", self.cwd.display()));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_sidebar_includes_music_when_present() {
        let music = home_dir().join("Music");
        if music.is_dir() {
            let items = build_sidebar_items();
            let found = items.iter().find(|it| it.label == "Music");
            assert!(found.is_some(), "expected Music section in sidebar");
            assert_eq!(found.unwrap().target, SidebarTarget::Local(music));
            assert_eq!(found.unwrap().section, "Favoritos");
        }
    }

    #[test]
    fn test_sidebar_includes_espacios() {
        let items = build_sidebar_items();
        assert!(items.iter().any(|it| it.section == "Espacios" && it.label == "Drive" && it.target == SidebarTarget::Drive));
        assert!(items.iter().any(|it| it.section == "Espacios" && it.label == "NotebookLM" && it.target == SidebarTarget::NotebookLM));
        assert!(items.iter().any(|it| it.section == "Espacios" && it.label == "Python" && it.target == SidebarTarget::PythonEnvs));
    }

    #[test]
    fn test_headless_render_all_spaces() {
        let mut finder = SequoiaFinder::new(home_dir(), None, true);
        let f_local = finder.render_frame_to_str(136, 38);
        assert!(f_local.contains("ESPACIOS"));
        assert!(f_local.contains("Drive"));
        assert!(f_local.contains("NotebookLM"));
        assert!(f_local.contains("Python"));

        finder.enter_drive_space(false);
        let f_drive = finder.render_frame_to_str(136, 38);
        assert!(f_drive.contains("Drive"));

        finder.enter_python_space(false);
        let f_py = finder.render_frame_to_str(136, 38);
        assert!(f_py.contains("Entornos Python"));
    }
}
