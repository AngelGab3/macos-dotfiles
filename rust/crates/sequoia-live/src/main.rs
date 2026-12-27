mod c_engine;
mod markdown;
mod py_bridge;
mod tex_engine;
mod theme;
mod tui;

use c_engine::{build_c_flowchart, run_c_code};
use markdown::{render_latex_str, render_markdown_str};
use py_bridge::PyWorkerManager;
use std::env;
use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use tui::{send_json_to_socket, LiveApp};

fn print_usage() {
    eprintln!("Uso:");
    eprintln!("  sequoia-live --socket <path>       Inicia el panel TUI escuchando en Unix socket");
    eprintln!("  sequoia-live send --socket <path>  Envía un comando JSON desde stdin al socket");
    eprintln!("  sequoia-live <archivo>             Vista/ejecución rápida (.md, .tex, .py, .c)");
}

fn run_standalone(path: &Path) {
    let Ok(content) = fs::read_to_string(path) else {
        eprintln!("No se pudo leer {}", path.display());
        std::process::exit(1);
    };
    let ext = path
        .extension()
        .map(|s| s.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    let width = 76usize;
    match ext.as_str() {
        "md" | "markdown" => {
            let (lines, _) = render_markdown_str(&content, width);
            for (_, l) in lines {
                println!("{}", l);
            }
        }
        "tex" | "ltx" => {
            let (lines, _) = render_latex_str(&content, width);
            for (_, l) in lines {
                println!("{}", l);
            }
        }
        "c" => {
            let out = run_c_code(&content, path.parent(), width);
            for l in out.lines {
                println!("{}", l);
            }
            println!();
            for l in build_c_flowchart(&content, width) {
                println!("{}", l);
            }
        }
        "py" => {
            let mut mgr = PyWorkerManager::new();
            let fname = path
                .file_name()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default();
            let out = mgr.exec_code(&content, &fname, path.parent(), width, |_| {});
            for l in out.lines {
                println!("{}", l);
            }
            for (t, p) in out.images {
                println!("[Imagen] {} -> {}", t, p.display());
            }
        }
        _ => {
            eprintln!("Extensión no soportada: .{}", ext);
            std::process::exit(1);
        }
    }
}

fn main() {
    let args: Vec<String> = env::args().collect();
    if args.len() < 2 {
        print_usage();
        std::process::exit(1);
    }

    if args[1] == "send" {
        let mut sock: Option<PathBuf> = None;
        let mut i = 2;
        while i < args.len() {
            if args[i] == "--socket" && i + 1 < args.len() {
                sock = Some(PathBuf::from(&args[i + 1]));
                i += 2;
            } else {
                i += 1;
            }
        }
        let Some(sock) = sock else {
            print_usage();
            std::process::exit(1);
        };
        let mut payload = String::new();
        if io::stdin().read_to_string(&mut payload).is_err() {
            std::process::exit(1);
        }
        if let Err(e) = send_json_to_socket(&sock, &payload) {
            eprintln!("Error enviando a socket: {}", e);
            std::process::exit(1);
        }
        return;
    }

    if args[1] == "--socket" && args.len() >= 3 {
        let sock = PathBuf::from(&args[2]);
        match LiveApp::new(sock) {
            Ok(mut app) => app.run(),
            Err(e) => {
                eprintln!("Error iniciando sequoia-live: {}", e);
                std::process::exit(1);
            }
        }
        return;
    }

    run_standalone(Path::new(&args[1]));
}
