mod app;
mod drive_ops;
mod git_ops;
mod macos_ops;
mod preview;
mod python_ops;
mod theme;

use app::SequoiaFinder;
use sequoia_core::config::{expand_path, home_dir};
use sequoia_core::macos::enriched_path;
use std::env;
use std::fs;
use std::path::PathBuf;

fn main() {
    env::set_var("PATH", enriched_path());
    if env::var_os("LANG").is_none() {
        env::set_var("LANG", "es_MX.UTF-8");
    }

    let args: Vec<String> = env::args().skip(1).collect();
    let mut cwd_file: Option<PathBuf> = None;
    let mut start_path = env::current_dir().unwrap_or_else(|_| home_dir());
    let mut render_test: Option<(usize, usize)> = None;

    let mut i = 0;
    while i < args.len() {
        let a = &args[i];
        if a == "--cwd-file" && i + 1 < args.len() {
            cwd_file = Some(expand_path(&args[i + 1]));
            i += 2;
        } else if let Some(rest) = a.strip_prefix("--cwd-file=") {
            cwd_file = Some(expand_path(rest));
            i += 1;
        } else if a == "--render-test" && i + 1 < args.len() {
            if let Some((w, h)) = args[i + 1].split_once('x') {
                if let (Ok(cols), Ok(rows)) = (w.parse::<usize>(), h.parse::<usize>()) {
                    render_test = Some((cols, rows));
                }
            }
            i += 2;
        } else if a == "-h" || a == "--help" {
            println!("Uso: sequoia-finder [ruta] [--cwd-file archivo]");
            return;
        } else {
            start_path = expand_path(a);
            i += 1;
        }
    }

    if !start_path.exists() || !start_path.is_dir() {
        start_path = home_dir();
    }
    let resolved = fs::canonicalize(&start_path).unwrap_or(start_path);

    if let Some((cols, rows)) = render_test {
        let mut finder = SequoiaFinder::new(resolved, cwd_file, true);
        let frame = finder.render_frame_to_str(cols, rows);
        println!("{}", frame);
        return;
    }

    let mut finder = SequoiaFinder::new(resolved, cwd_file, false);
    finder.run();
}
