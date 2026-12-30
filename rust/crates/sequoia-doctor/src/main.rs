use sequoia_core::config::{cache_dir, config_file, home_dir, scripts_bin_dir};
use sequoia_core::features::features_file;
use sequoia_core::macos::{resolve_bin, run_command_timeout};
use serde::Serialize;
use serde_json::Value;
use std::env;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::{self, Command};
use std::time::Duration;

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
enum Level {
    Ok,
    Warn,
    Error,
}

#[derive(Debug, Clone, Serialize)]
struct CheckItem {
    group: String,
    name: String,
    status: Level,
    detail: String,
    fix: String,
}

impl CheckItem {
    fn ok(group: &str, name: &str, detail: impl Into<String>) -> Self {
        Self {
            group: group.to_string(),
            name: name.to_string(),
            status: Level::Ok,
            detail: detail.into(),
            fix: String::new(),
        }
    }
    fn warn(group: &str, name: &str, detail: impl Into<String>, fix: impl Into<String>) -> Self {
        Self {
            group: group.to_string(),
            name: name.to_string(),
            status: Level::Warn,
            detail: detail.into(),
            fix: fix.into(),
        }
    }
    fn err(group: &str, name: &str, detail: impl Into<String>, fix: impl Into<String>) -> Self {
        Self {
            group: group.to_string(),
            name: name.to_string(),
            status: Level::Error,
            detail: detail.into(),
            fix: fix.into(),
        }
    }
}

fn check_symlinks(out: &mut Vec<CheckItem>) {
    let home = home_dir();
    let targets = [
        ("~/Scripts", home.join("Scripts"), "stow -v -t ~ scripts"),
        (
            "~/.config/aerospace",
            home.join(".config/aerospace"),
            "stow -v -t ~ aerospace",
        ),
        (
            "~/.config/ubersicht",
            home.join(".config/ubersicht"),
            "stow -v -t ~ ubersicht",
        ),
        (
            "~/.config/wal",
            home.join(".config/wal"),
            "stow --restow -t ~ wal",
        ),
        (
            "~/.config/kitty",
            home.join(".config/kitty"),
            "stow -v -t ~ kitty",
        ),
        (
            "~/.config/nvim",
            home.join(".config/nvim"),
            "stow -v -t ~ nvim",
        ),
        (
            "~/.config/borders",
            home.join(".config/borders"),
            "stow -v -t ~ borders",
        ),
        (
            "~/.config/lazygit",
            home.join(".config/lazygit"),
            "stow -v -t ~ lazygit",
        ),
        (
            "~/.config/zsh",
            home.join(".config/zsh"),
            "stow -v -t ~ zsh",
        ),
    ];

    for (label, path, fix) in targets {
        if path.exists() {
            let meta = fs::symlink_metadata(&path).ok();
            let is_link = meta.map(|m| m.file_type().is_symlink()).unwrap_or(false);
            if is_link {
                out.push(CheckItem::ok("Symlinks", label, "symlink activo"));
            } else {
                out.push(CheckItem::ok(
                    "Symlinks",
                    label,
                    "directorio presente (symlinks internos)",
                ));
            }
        } else {
            out.push(CheckItem::err("Symlinks", label, "no existe", fix));
        }
    }
}

fn check_cli_deps(out: &mut Vec<CheckItem>) {
    let deps = [
        ("aerospace", "brew install --cask nikitabobko/tap/aerospace"),
        ("borders", "brew install felixkratz/formulae/borders"),
        ("wal", "uv tool install pywal16"),
        ("kitty", "brew install --cask kitty"),
        ("nvim", "brew install neovim"),
        ("ffmpeg", "brew install ffmpeg"),
        ("blueutil", "brew install blueutil"),
        ("SwitchAudioSource", "brew install switchaudio-osx"),
        ("zoxide", "brew install zoxide"),
        ("fzf", "brew install fzf"),
        ("stow", "brew install stow"),
        ("swiftc", "xcode-select --install"),
    ];
    for (bin, fix) in deps {
        let resolved = resolve_bin(bin, &[]);
        let found = Path::new(&resolved).is_file();
        if found {
            out.push(CheckItem::ok("CLI", bin, resolved));
        } else {
            let is_optional = matches!(bin, "blueutil" | "SwitchAudioSource" | "swiftc");
            if is_optional {
                out.push(CheckItem::warn("CLI", bin, "no encontrado", fix));
            } else {
                out.push(CheckItem::err("CLI", bin, "no encontrado", fix));
            }
        }
    }
}

fn check_rust_bins(out: &mut Vec<CheckItem>) {
    let bin_dir = scripts_bin_dir();
    let bins = [
        "sequoia-fetch",
        "sequoia-finder",
        "sequoia-comandos",
        "sequoia-pomo",
        "sequoia-lock",
        "sequoia-yt",
        "sequoia-dj",
        "sequoia-ada",
        "sequoia-live",
        "sequoia-notebook",
        "sequoia-doctor",
    ];
    for name in bins {
        let p = bin_dir.join(name);
        if let Ok(meta) = fs::metadata(&p) {
            let exec = (meta.permissions().mode() & 0o111) != 0;
            if exec {
                let mb = meta.len() as f64 / (1024.0 * 1024.0);
                out.push(CheckItem::ok(
                    "Rust",
                    name,
                    format!("ejecutable ({:.1} MB)", mb),
                ));
            } else {
                out.push(CheckItem::err(
                    "Rust",
                    name,
                    "sin permiso +x",
                    format!("chmod +x {}", p.display()),
                ));
            }
        } else {
            out.push(CheckItem::err(
                "Rust",
                name,
                "binario faltante",
                "~/Documents/Linux/rust/build.sh",
            ));
        }
    }

    let qn = home_dir().join("Scripts/widgets/quick_note_overlay");
    if qn.is_file() {
        out.push(CheckItem::ok(
            "Overlays",
            "quick_note_overlay",
            "compilado",
        ));
    } else {
        out.push(CheckItem::warn(
            "Overlays",
            "quick_note_overlay",
            "no compilado",
            "swiftc -O -framework AppKit -framework Foundation ~/Scripts/widgets/quick_note_overlay.swift -o ~/Scripts/widgets/quick_note_overlay",
        ));
    }
}

fn pgrep_count(pattern: &str, exact: bool) -> usize {
    let mut cmd = Command::new("/usr/bin/pgrep");
    if exact {
        cmd.args(["-x", pattern]);
    } else {
        cmd.args(["-f", pattern]);
    }
    let Ok(out) = run_command_timeout(&mut cmd, Duration::from_millis(400)) else {
        return 0;
    };
    if !out.status.success() {
        return 0;
    }
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter(|l| !l.trim().is_empty())
        .count()
}

fn check_http(url: &str) -> bool {
    let agent = ureq::AgentBuilder::new()
        .timeout(Duration::from_millis(450))
        .build();
    agent
        .get(url)
        .call()
        .map(|r| (200..300).contains(&r.status()))
        .unwrap_or(false)
}

fn check_services(out: &mut Vec<CheckItem>) {
    let procs = [
        ("AeroSpace", "AeroSpace", true, "open -a AeroSpace"),
        ("borders", "borders", true, "brew services start borders"),
        ("Übersicht", "bersicht\\.app", false, "open -a Übersicht"),
    ];
    for (label, pat, exact, fix) in procs {
        let count = pgrep_count(pat, exact);
        match count {
            0 => out.push(CheckItem::warn("Servicios", label, "no está corriendo", fix)),
            1 => out.push(CheckItem::ok("Servicios", label, "activo")),
            n => out.push(CheckItem::warn(
                "Servicios",
                label,
                format!("{} instancias detectadas", n),
                format!("pkill -f '{}' && {}", pat, fix),
            )),
        }
    }

    let yt_n = pgrep_count("sequoia-yt", true);
    if check_http("http://127.0.0.1:8767/health") {
        if yt_n > 1 {
            out.push(CheckItem::warn(
                "Servicios",
                "sequoia-yt :8767",
                format!("online pero {} procesos", yt_n),
                "pkill -x sequoia-yt && ~/Scripts/widgets/actions.sh yt-ensure",
            ));
        } else {
            out.push(CheckItem::ok("Servicios", "sequoia-yt :8767", "online"));
        }
    } else {
        out.push(CheckItem::warn(
            "Servicios",
            "sequoia-yt :8767",
            "offline (se inicia al usar música)",
            "~/Scripts/widgets/actions.sh yt-ensure",
        ));
    }

    if check_http("http://127.0.0.1:8765/health") {
        out.push(CheckItem::ok("Servicios", "Kandly :8765", "online"));
    } else {
        out.push(CheckItem::warn(
            "Servicios",
            "Kandly :8765",
            "offline",
            "~/Scripts/widgets/actions.sh kandly-start-server",
        ));
    }

    let eq_n = pgrep_count("SequoiaEQ.app/Contents/MacOS/audio_eq_engine", false);
    if eq_n > 0 {
        out.push(CheckItem::ok("Servicios", "SequoiaEQ.app", "activo"));
    } else {
        out.push(CheckItem::ok(
            "Servicios",
            "SequoiaEQ.app",
            "en reposo (EQ apagado)",
        ));
    }
}

fn check_themes_and_cache(out: &mut Vec<CheckItem>) {
    let home = home_dir();
    let files = [
        (
            "colors-ubersicht.json",
            home.join(".cache/wal/colors-ubersicht.json"),
            "~/Scripts/set_wallpaper.sh --current",
        ),
        (
            "colors-borders.sh",
            home.join(".cache/wal/colors-borders.sh"),
            "~/Scripts/set_wallpaper.sh --current",
        ),
        (
            ".last_wallpaper",
            home.join(".last_wallpaper"),
            "~/Scripts/set_wallpaper.sh",
        ),
    ];
    for (label, path, fix) in files {
        if path.is_file() {
            out.push(CheckItem::ok("Temas", label, "presente"));
        } else {
            out.push(CheckItem::warn("Temas", label, "faltante", fix));
        }
    }

    let presets = [
        "light/sequoia-monochrome-light.json",
        "light/nordic-chalk.json",
        "dark/bohr-noir.json",
        "dark/everforest-slate.json",
    ];
    for rel in presets {
        let p = home.join(".config/wal/colorschemes").join(rel);
        if p.is_file() {
            out.push(CheckItem::ok("Temas", rel, "disponible"));
        } else {
            out.push(CheckItem::warn(
                "Temas",
                rel,
                "no enlazado",
                "stow --restow -t ~ wal",
            ));
        }
    }
}

fn check_json_file(out: &mut Vec<CheckItem>, label: &str, path: &Path, optional: bool) {
    if !path.is_file() {
        if optional {
            out.push(CheckItem::ok("Config", label, "usando defaults"));
        } else {
            out.push(CheckItem::warn(
                "Config",
                label,
                "no creado aún",
                "~/Scripts/bin/sequoia-fetch dock >/dev/null",
            ));
        }
        return;
    }
    match fs::read_to_string(path).and_then(|s| {
        serde_json::from_str::<Value>(&s)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))
    }) {
        Ok(_) => out.push(CheckItem::ok("Config", label, "JSON válido")),
        Err(e) => out.push(CheckItem::err(
            "Config",
            label,
            format!("JSON inválido: {}", e),
            format!("Revisa o respalda {}", path.display()),
        )),
    }
}

fn check_configs_and_fonts(out: &mut Vec<CheckItem>) {
    check_json_file(out, "config.json", &config_file(), false);
    check_json_file(out, "features.json", &features_file(), true);

    let notes_dir = home_dir().join("Notes/diario");
    if notes_dir.is_dir() {
        out.push(CheckItem::ok("Config", "~/Notes/diario", "presente"));
    } else {
        out.push(CheckItem::warn(
            "Config",
            "~/Notes/diario",
            "no existe aún",
            "mkdir -p ~/Notes/diario",
        ));
    }

    let cdir = cache_dir();
    out.push(CheckItem::ok(
        "Config",
        "cache",
        cdir.display().to_string(),
    ));

    let sound_kit = home_dir().join("Scripts/widgets/sound_kit.sh");
    if sound_kit.is_file() {
        out.push(CheckItem::ok("Config", "sound_kit.sh", "disponible"));
    } else {
        out.push(CheckItem::warn(
            "Config",
            "sound_kit.sh",
            "faltante",
            "stow --restow -t ~ scripts",
        ));
    }

    let mut fc_cmd = Command::new("/usr/bin/system_profiler");
    // Avoid slow system_profiler; check standard font directories directly.
    let _ = &mut fc_cmd;
    let font_dirs = [
        home_dir().join("Library/Fonts"),
        Path::new("/Library/Fonts").to_path_buf(),
        Path::new("/System/Library/Fonts/Supplemental").to_path_buf(),
    ];
    let mut has_jb = false;
    let mut has_stix = false;
    for dir in font_dirs {
        if let Ok(rd) = fs::read_dir(dir) {
            for e in rd.flatten() {
                let n = e.file_name().to_string_lossy().to_ascii_lowercase();
                if n.contains("jetbrains") {
                    has_jb = true;
                }
                if n.contains("stix") {
                    has_stix = true;
                }
            }
        }
    }
    if has_jb {
        out.push(CheckItem::ok("Fuentes", "JetBrainsMono", "instalada"));
    } else {
        out.push(CheckItem::warn(
            "Fuentes",
            "JetBrainsMono",
            "no detectada en Font dirs",
            "brew install --cask font-jetbrains-mono-nerd-font",
        ));
    }
    if has_stix {
        out.push(CheckItem::ok("Fuentes", "STIXGeneral", "instalada"));
    } else {
        out.push(CheckItem::warn(
            "Fuentes",
            "STIXGeneral",
            "no detectada (math-clock usará fallback serif)",
            "Instalar STIXGeneral / verificar Font Book",
        ));
    }
}

fn summarize(checks: &[CheckItem]) -> (usize, usize, usize) {
    let mut ok = 0;
    let mut warn = 0;
    let mut err = 0;
    for c in checks {
        match c.status {
            Level::Ok => ok += 1,
            Level::Warn => warn += 1,
            Level::Error => err += 1,
        }
    }
    (ok, warn, err)
}

fn print_pretty(checks: &[CheckItem]) {
    let (ok, warn, err) = summarize(checks);
    println!("\x1b[1mSequoia Doctor\x1b[0m — diagnóstico de solo lectura\n");
    let mut last_group = String::new();
    for c in checks {
        if c.group != last_group {
            if !last_group.is_empty() {
                println!();
            }
            println!("\x1b[1;36m[{}]\x1b[0m", c.group);
            last_group = c.group.clone();
        }
        let badge = match c.status {
            Level::Ok => "\x1b[32m✓\x1b[0m",
            Level::Warn => "\x1b[33m⚠\x1b[0m",
            Level::Error => "\x1b[31m✗\x1b[0m",
        };
        println!("  {} {:<28} {}", badge, c.name, c.detail);
        if !c.fix.is_empty() {
            println!("      \x1b[2m→ {}\x1b[0m", c.fix);
        }
    }
    println!(
        "\n\x1b[1mResumen:\x1b[0m \x1b[32m{} ok\x1b[0m · \x1b[33m{} avisos\x1b[0m · \x1b[31m{} errores\x1b[0m",
        ok, warn, err
    );
}

fn main() {
    let args: Vec<String> = env::args().collect();
    let as_json = args.iter().any(|a| a == "--json");

    let mut checks = Vec::new();
    check_symlinks(&mut checks);
    check_cli_deps(&mut checks);
    check_rust_bins(&mut checks);
    check_services(&mut checks);
    check_themes_and_cache(&mut checks);
    check_configs_and_fonts(&mut checks);

    let (ok, warn, err) = summarize(&checks);
    if as_json {
        let payload = serde_json::json!({
            "ok": ok,
            "warnings": warn,
            "errors": err,
            "checks": checks,
        });
        println!("{}", payload);
    } else {
        print_pretty(&checks);
    }
    if err > 0 {
        process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_summarize_counts() {
        let items = vec![
            CheckItem::ok("G", "a", "fine"),
            CheckItem::warn("G", "b", "meh", "fix"),
            CheckItem::err("G", "c", "bad", "fix"),
            CheckItem::ok("G", "d", "fine"),
        ];
        assert_eq!(summarize(&items), (2, 1, 1));
    }

    #[test]
    fn test_check_json_file_validation() {
        let base = std::env::temp_dir().join("sequoia-doctor-json-test");
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(&base).unwrap();
        let good = base.join("good.json");
        let bad = base.join("bad.json");
        fs::write(&good, r#"{"a":1}"#).unwrap();
        fs::write(&bad, r#"{bad"#).unwrap();

        let mut out = Vec::new();
        check_json_file(&mut out, "good", &good, false);
        check_json_file(&mut out, "bad", &bad, false);
        assert_eq!(out[0].status, Level::Ok);
        assert_eq!(out[1].status, Level::Error);

        let _ = fs::remove_dir_all(&base);
    }
}
