mod adapter;
mod app;
mod theme;

use adapter::{
    add_source_auto, check_auth, download_studio, downloads_cache_dir, is_nlm_installed,
    list_notebooks, list_sources, nlm_bin, query_notebook, resolve_notebook_by_query,
};
use app::SequoiaNotebook;
use sequoia_core::macos::enriched_path;
use std::env;
use std::process::Command;

fn print_help() {
    println!(
        "Uso: sequoia-notebook [comando]\n\n\
         Sin argumentos: abre la TUI de NotebookLM.\n\
         --add-source <ruta|url>     Abre la TUI eligiendo cuaderno para añadir la fuente\n\
         --render-test WxH           Render headless para verificación\n\n\
         Subcomandos CLI (para Ada / terminal):\n\
           status                                  Estado de nlm y autenticación\n\
           list [--json]                           Listar cuadernos\n\
           sources <cuaderno> [--json]             Listar fuentes de un cuaderno\n\
           ask <cuaderno> <pregunta>               Preguntar directo al cuaderno\n\
           add-source <cuaderno> <ruta-o-url>      Añadir fuente al cuaderno\n\
           audio-play <cuaderno>                   Descargar y reproducir Audio Overview (mpv)"
    );
}

fn main() {
    env::set_var("PATH", enriched_path());
    if env::var_os("LANG").is_none() {
        env::set_var("LANG", "es_MX.UTF-8");
    }

    let args: Vec<String> = env::args().skip(1).collect();
    if args.is_empty() {
        let mut app = SequoiaNotebook::new(None, false);
        app.run();
        return;
    }

    match args[0].as_str() {
        "-h" | "--help" => print_help(),
        "--render-test" => {
            let (w, h) = args
                .get(1)
                .and_then(|s| s.split_once('x'))
                .and_then(|(a, b)| Some((a.parse().ok()?, b.parse().ok()?)))
                .unwrap_or((136, 38));
            let mut app = SequoiaNotebook::new(None, true);
            println!("{}", app.render_frame_to_str(w, h));
        }
        "--add-source" => {
            let src = args.get(1).cloned();
            let mut app = SequoiaNotebook::new(src, false);
            app.run();
        }
        "status" => {
            let installed = is_nlm_installed();
            let (auth_ok, note) = if installed {
                check_auth()
            } else {
                (false, "nlm no instalado".into())
            };
            let json_out = serde_json::json!({
                "installed": installed,
                "bin": nlm_bin(),
                "authenticated": auth_ok,
                "message": note,
            });
            println!("{}", json_out);
            if !installed || !auth_ok {
                std::process::exit(1);
            }
        }
        "list" => {
            let as_json = args.iter().any(|a| a == "--json");
            match list_notebooks() {
                Ok(nbs) => {
                    if as_json {
                        println!("{}", serde_json::to_string_pretty(&nbs).unwrap_or_default());
                    } else {
                        for nb in nbs {
                            println!("{} ({} fuentes)  [{}]", nb.title, nb.source_count, nb.id);
                        }
                    }
                }
                Err(e) => {
                    eprintln!("Error: {}", e);
                    std::process::exit(1);
                }
            }
        }
        "sources" => {
            let Some(query) = args.get(1) else {
                eprintln!("Uso: sequoia-notebook sources <cuaderno> [--json]");
                std::process::exit(1);
            };
            let as_json = args.iter().any(|a| a == "--json");
            match resolve_notebook_by_query(query).and_then(|nb| list_sources(&nb.id)) {
                Ok(srcs) => {
                    if as_json {
                        println!("{}", serde_json::to_string_pretty(&srcs).unwrap_or_default());
                    } else {
                        for s in srcs {
                            println!("[{}] {} ({})", s.kind, s.title, s.id);
                        }
                    }
                }
                Err(e) => {
                    eprintln!("Error: {}", e);
                    std::process::exit(1);
                }
            }
        }
        "ask" => {
            if args.len() < 3 {
                eprintln!("Uso: sequoia-notebook ask <cuaderno> <pregunta>");
                std::process::exit(1);
            }
            let query = &args[1];
            let question = args[2..].join(" ");
            match resolve_notebook_by_query(query)
                .and_then(|nb| query_notebook(&nb.id, &question, None, None).map(|m| (nb, m)))
            {
                Ok((nb, msg)) => {
                    println!("Cuaderno: {}\n", nb.title);
                    println!("{}", msg.content);
                    if !msg.citations.is_empty() {
                        println!("\nCitas:");
                        for c in msg.citations {
                            println!("  {}", c);
                        }
                    }
                }
                Err(e) => {
                    eprintln!("Error: {}", e);
                    std::process::exit(1);
                }
            }
        }
        "add-source" => {
            if args.len() < 3 {
                eprintln!("Uso: sequoia-notebook add-source <cuaderno> <ruta-o-url>");
                std::process::exit(1);
            }
            let query = &args[1];
            let src = &args[2];
            match resolve_notebook_by_query(query).and_then(|nb| add_source_auto(&nb.id, src)) {
                Ok(msg) => println!("{}", msg),
                Err(e) => {
                    eprintln!("Error: {}", e);
                    std::process::exit(1);
                }
            }
        }
        "audio-play" => {
            let Some(query) = args.get(1) else {
                eprintln!("Uso: sequoia-notebook audio-play <cuaderno>");
                std::process::exit(1);
            };
            match resolve_notebook_by_query(query)
                .and_then(|nb| download_studio(&nb.id, None, "audio", &downloads_cache_dir()))
            {
                Ok(path) => {
                    println!("Reproduciendo {}", path.display());
                    let _ = Command::new("mpv").arg(&path).status();
                }
                Err(e) => {
                    eprintln!("Error: {}", e);
                    std::process::exit(1);
                }
            }
        }
        other => {
            eprintln!("Comando desconocido: {}", other);
            print_help();
            std::process::exit(1);
        }
    }
}
