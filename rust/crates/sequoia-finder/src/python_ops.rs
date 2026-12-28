use sequoia_core::config::{home_dir, scripts_dir};
use sequoia_core::macos::{resolve_bin, run_command_timeout};
use serde::Deserialize;
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PyEnvKind {
    Conda,
    ProjectVenv,
    UvTool,
}

impl PyEnvKind {
    pub fn badge(&self) -> &'static str {
        match self {
            PyEnvKind::Conda => "CONDA",
            PyEnvKind::ProjectVenv => "UV/.VENV",
            PyEnvKind::UvTool => "UV TOOL",
        }
    }
}

#[derive(Debug, Clone)]
pub struct PyEnvInfo {
    pub name: String,
    pub kind: PyEnvKind,
    pub path: PathBuf,
    pub project_dir: Option<PathBuf>,
    pub python_bin: PathBuf,
    pub python_version: String,
    pub size_bytes: Option<u64>,
}

#[derive(Debug, Deserialize)]
struct PipPkg {
    name: String,
    version: String,
}

pub fn parse_pyvenv_cfg_version(cfg_path: &Path) -> Option<String> {
    let txt = fs::read_to_string(cfg_path).ok()?;
    for line in txt.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed
            .strip_prefix("version_info =")
            .or_else(|| trimmed.strip_prefix("version ="))
            .or_else(|| trimmed.strip_prefix("version="))
        {
            let v = rest.trim();
            if !v.is_empty() {
                // Shorten e.g. 3.12.12.final.0 -> 3.12.12
                let short: Vec<&str> = v.split('.').take(3).collect();
                let cleaned: Vec<&str> = short
                    .into_iter()
                    .take_while(|p| p.chars().all(|c| c.is_ascii_digit()))
                    .collect();
                if !cleaned.is_empty() {
                    return Some(cleaned.join("."));
                }
                return Some(v.to_string());
            }
        }
    }
    None
}

pub fn parse_conda_python_version(env_dir: &Path) -> Option<String> {
    let meta = env_dir.join("conda-meta");
    let rd = fs::read_dir(meta).ok()?;
    for de in rd.flatten() {
        let nm = de.file_name().to_string_lossy().into_owned();
        if let Some(rest) = nm.strip_prefix("python-").and_then(|s| s.strip_suffix(".json")) {
            let ver = rest.split('-').next().unwrap_or(rest);
            if !ver.is_empty() && ver.chars().next().map(|c| c.is_ascii_digit()).unwrap_or(false) {
                return Some(ver.to_string());
            }
        }
    }
    None
}

/// Fast O(1) stat-only badge for local project folders in normal Finder view.
pub fn detect_project_python_badge(dir: &Path) -> Option<String> {
    for venv_name in [".venv", "venv"] {
        let cfg = dir.join(venv_name).join("pyvenv.cfg");
        if cfg.is_file() {
            if let Some(ver) = parse_pyvenv_cfg_version(&cfg) {
                let major_minor: Vec<&str> = ver.split('.').take(2).collect();
                return Some(format!("py · {} {}", venv_name, major_minor.join(".")));
            }
            return Some(format!("py · {}", venv_name));
        }
    }
    if dir.join("pyproject.toml").is_file() {
        return Some("py · uv/proj".to_string());
    }
    if dir.join("environment.yml").is_file() || dir.join("environment.yaml").is_file() {
        return Some("py · conda".to_string());
    }
    None
}

fn find_python_bin(env_dir: &Path) -> PathBuf {
    let p1 = env_dir.join("bin").join("python");
    if p1.is_file() || p1.is_symlink() {
        return p1;
    }
    env_dir.join("bin").join("python3")
}

fn walk_for_venvs(dir: &Path, depth: usize, max_depth: usize, seen: &mut HashSet<PathBuf>, out: &mut Vec<PyEnvInfo>) {
    if depth > max_depth {
        return;
    }
    let Ok(rd) = fs::read_dir(dir) else {
        return;
    };
    for de in rd.flatten() {
        let name = de.file_name().to_string_lossy().into_owned();
        let p = de.path();
        if !p.is_dir() {
            continue;
        }
        if name == ".venv" || name == "venv" {
            let cfg = p.join("pyvenv.cfg");
            if cfg.is_file() {
                let canon = fs::canonicalize(&p).unwrap_or_else(|_| p.clone());
                if seen.insert(canon) {
                    let proj = dir.to_path_buf();
                    let proj_name = proj
                        .file_name()
                        .map(|s| s.to_string_lossy().into_owned())
                        .unwrap_or_else(|| name.clone());
                    let ver = parse_pyvenv_cfg_version(&cfg).unwrap_or_else(|| "?".into());
                    out.push(PyEnvInfo {
                        name: proj_name,
                        kind: PyEnvKind::ProjectVenv,
                        python_bin: find_python_bin(&p),
                        path: p,
                        project_dir: Some(proj),
                        python_version: ver,
                        size_bytes: None,
                    });
                }
            }
            continue;
        }
        if name.starts_with('.')
            || matches!(
                name.as_str(),
                "node_modules" | "target" | "Library" | "__pycache__" | "dist" | "build" | "venv"
            )
        {
            continue;
        }
        walk_for_venvs(&p, depth + 1, max_depth, seen, out);
    }
}

pub fn discover_python_envs() -> Vec<PyEnvInfo> {
    let home = home_dir();
    let mut out = Vec::new();
    let mut seen = HashSet::new();

    // 1. Conda base + envs
    let conda_roots = [
        PathBuf::from("/opt/miniconda3"),
        home.join("miniconda3"),
        home.join("anaconda3"),
    ];
    for root in &conda_roots {
        if root.join("conda-meta").is_dir() {
            let canon = fs::canonicalize(root).unwrap_or_else(|_| root.clone());
            if seen.insert(canon) {
                let ver = parse_conda_python_version(root).unwrap_or_else(|| "?".into());
                out.push(PyEnvInfo {
                    name: "base".into(),
                    kind: PyEnvKind::Conda,
                    python_bin: find_python_bin(root),
                    path: root.clone(),
                    project_dir: None,
                    python_version: ver,
                    size_bytes: None,
                });
            }
        }
        let envs_dir = root.join("envs");
        if let Ok(rd) = fs::read_dir(&envs_dir) {
            for de in rd.flatten() {
                let p = de.path();
                if !p.is_dir() {
                    continue;
                }
                let name = de.file_name().to_string_lossy().into_owned();
                if name.starts_with('.') {
                    continue;
                }
                let canon = fs::canonicalize(&p).unwrap_or_else(|_| p.clone());
                if seen.insert(canon) {
                    let ver = parse_conda_python_version(&p).unwrap_or_else(|| "?".into());
                    out.push(PyEnvInfo {
                        name,
                        kind: PyEnvKind::Conda,
                        python_bin: find_python_bin(&p),
                        path: p,
                        project_dir: None,
                        python_version: ver,
                        size_bytes: None,
                    });
                }
            }
        }
    }

    // 2. Local project .venv / venv (shallow bounded scan)
    let search_roots = [
        home.join("Documents"),
        home.join("Notes"),
        home.join("Projects"),
    ];
    for sr in &search_roots {
        if sr.is_dir() {
            walk_for_venvs(sr, 0, 3, &mut seen, &mut out);
        }
    }

    // 3. uv tool environments
    let uv_tools = home.join(".local/share/uv/tools");
    if let Ok(rd) = fs::read_dir(&uv_tools) {
        for de in rd.flatten() {
            let p = de.path();
            if !p.is_dir() {
                continue;
            }
            let name = de.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') {
                continue;
            }
            let cfg = p.join("pyvenv.cfg");
            if !cfg.is_file() {
                continue;
            }
            let canon = fs::canonicalize(&p).unwrap_or_else(|_| p.clone());
            if seen.insert(canon) {
                let ver = parse_pyvenv_cfg_version(&cfg).unwrap_or_else(|| "?".into());
                out.push(PyEnvInfo {
                    name,
                    kind: PyEnvKind::UvTool,
                    python_bin: find_python_bin(&p),
                    path: p,
                    project_dir: None,
                    python_version: ver,
                    size_bytes: None,
                });
            }
        }
    }

    out.sort_by(|a, b| {
        let ord = |k: &PyEnvKind| match k {
            PyEnvKind::ProjectVenv => 0,
            PyEnvKind::Conda => 1,
            PyEnvKind::UvTool => 2,
        };
        ord(&a.kind)
            .cmp(&ord(&b.kind))
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    out
}

pub fn compute_env_size(path: &Path) -> u64 {
    let mut cmd = Command::new("/usr/bin/du");
    cmd.args(["-sk"]).arg(path);
    if let Ok(out) = run_command_timeout(&mut cmd, Duration::from_secs(6)) {
        if out.status.success() {
            let txt = String::from_utf8_lossy(&out.stdout);
            if let Some(tok) = txt.split_whitespace().next() {
                if let Ok(kib) = tok.parse::<u64>() {
                    return kib.saturating_mul(1024);
                }
            }
        }
    }
    0
}

pub fn list_env_packages(env: &PyEnvInfo) -> Vec<(String, String)> {
    let uv = resolve_bin("uv", &[&format!("{}/.local/bin/uv", home_dir().display())]);
    let mut cmd = Command::new(&uv);
    cmd.args(["pip", "list", "--python"])
        .arg(&env.python_bin)
        .args(["--format", "json"]);
    if let Ok(out) = run_command_timeout(&mut cmd, Duration::from_secs(8)) {
        if out.status.success() {
            if let Ok(pkgs) = serde_json::from_slice::<Vec<PipPkg>>(&out.stdout) {
                return pkgs.into_iter().map(|p| (p.name, p.version)).collect();
            }
        }
    }

    let mut fb = Command::new(&env.python_bin);
    fb.args(["-m", "pip", "list", "--format", "json"]);
    if let Ok(out) = run_command_timeout(&mut fb, Duration::from_secs(8)) {
        if out.status.success() {
            if let Ok(pkgs) = serde_json::from_slice::<Vec<PipPkg>>(&out.stdout) {
                return pkgs.into_iter().map(|p| (p.name, p.version)).collect();
            }
        }
    }
    Vec::new()
}

pub fn open_kitty_with_env(env: &PyEnvInfo) -> (bool, String) {
    let kitty_win = scripts_dir().join("kitty_win.sh");
    let work_dir = env
        .project_dir
        .clone()
        .unwrap_or_else(home_dir);
    let qdir = format!("'{}'", work_dir.display().to_string().replace('\'', "'\\''"));
    let shell_cmd = match env.kind {
        PyEnvKind::Conda => {
            let qname = env.name.replace('\'', "'\\''");
            format!(
                "cd {qdir} && eval \"$(/opt/miniconda3/bin/conda shell.zsh hook 2>/dev/null || conda shell.zsh hook)\" && conda activate '{qname}' && exec zsh"
            )
        }
        PyEnvKind::ProjectVenv | PyEnvKind::UvTool => {
            let act = env.path.join("bin").join("activate");
            let qact = format!("'{}'", act.display().to_string().replace('\'', "'\\''"));
            format!("cd {qdir} && source {qact} && exec zsh")
        }
    };
    let ok = Command::new("/bin/bash")
        .arg(&kitty_win)
        .args(["--title", &format!("py: {}", env.name)])
        .args(["/bin/zsh", "-ilc", &shell_cmd])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .is_ok();
    if ok {
        (true, format!("✓ Kitty abierto con {}", env.name))
    } else {
        (false, "No se pudo abrir Kitty".into())
    }
}

pub fn create_uv_venv(project_dir: &Path, py_version: Option<&str>) -> (bool, String) {
    let uv = resolve_bin("uv", &[&format!("{}/.local/bin/uv", home_dir().display())]);
    let mut cmd = Command::new(&uv);
    cmd.arg("venv").current_dir(project_dir);
    if let Some(v) = py_version.filter(|s| !s.trim().is_empty()) {
        cmd.args(["--python", v.trim()]);
    }
    match run_command_timeout(&mut cmd, Duration::from_secs(60)) {
        Ok(out) if out.status.success() => (
            true,
            format!(
                "✓ .venv creado en {}",
                project_dir
                    .file_name()
                    .map(|s| s.to_string_lossy().into_owned())
                    .unwrap_or_else(|| project_dir.display().to_string())
            ),
        ),
        Ok(out) => {
            let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
            (
                false,
                format!(
                    "Error uv venv: {}",
                    err.lines().last().unwrap_or("falló")
                ),
            )
        }
        Err(e) => (false, format!("Error uv venv: {}", e)),
    }
}

pub fn create_conda_env(name: &str, py_version: &str) -> (bool, String) {
    let conda = resolve_bin("conda", &["/opt/miniconda3/bin/conda"]);
    let ver = if py_version.trim().is_empty() {
        "3.12"
    } else {
        py_version.trim()
    };
    let mut cmd = Command::new(&conda);
    cmd.args(["create", "-y", "-n", name.trim(), &format!("python={}", ver)]);
    match run_command_timeout(&mut cmd, Duration::from_secs(180)) {
        Ok(out) if out.status.success() => (true, format!("✓ Conda env '{}' creado ({})", name, ver)),
        Ok(out) => {
            let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
            (
                false,
                format!(
                    "Error conda create: {}",
                    err.lines().last().unwrap_or("falló")
                ),
            )
        }
        Err(e) => (false, format!("Error conda create: {}", e)),
    }
}

pub fn install_package_in_env(env: &PyEnvInfo, pkg: &str) -> (bool, String) {
    let pkgs: Vec<&str> = pkg.split_whitespace().collect();
    if pkgs.is_empty() {
        return (false, "Escribe al menos un paquete".into());
    }
    let uv = resolve_bin("uv", &[&format!("{}/.local/bin/uv", home_dir().display())]);
    let mut cmd = Command::new(&uv);
    cmd.args(["pip", "install", "--python"])
        .arg(&env.python_bin)
        .args(&pkgs);
    match run_command_timeout(&mut cmd, Duration::from_secs(180)) {
        Ok(out) if out.status.success() => (
            true,
            format!("✓ Instalado '{}' en {}", pkg.trim(), env.name),
        ),
        Ok(out) => {
            let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
            (
                false,
                format!(
                    "Error al instalar: {}",
                    err.lines().last().unwrap_or("falló")
                ),
            )
        }
        Err(e) => (false, format!("Error al instalar: {}", e)),
    }
}

pub fn remove_python_env(env: &PyEnvInfo) -> (bool, String) {
    match env.kind {
        PyEnvKind::Conda => {
            if env.name == "base" {
                return (false, "No se puede eliminar el entorno base de Conda".into());
            }
            let conda = resolve_bin("conda", &["/opt/miniconda3/bin/conda"]);
            let mut cmd = Command::new(&conda);
            cmd.args(["env", "remove", "-y", "-n", &env.name]);
            match run_command_timeout(&mut cmd, Duration::from_secs(120)) {
                Ok(out) if out.status.success() => {
                    (true, format!("✓ Conda env '{}' eliminado", env.name))
                }
                Ok(out) => {
                    let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
                    (
                        false,
                        format!(
                            "Error al eliminar: {}",
                            err.lines().last().unwrap_or("falló")
                        ),
                    )
                }
                Err(e) => (false, format!("Error al eliminar: {}", e)),
            }
        }
        PyEnvKind::ProjectVenv => {
            let ok = Command::new("/usr/bin/trash")
                .arg(&env.path)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .map(|s| s.success())
                .unwrap_or(false);
            if ok {
                (true, format!("✓ .venv enviado a Papelera ({})", env.name))
            } else {
                (false, format!("No se pudo borrar {}", env.path.display()))
            }
        }
        PyEnvKind::UvTool => {
            let uv = resolve_bin("uv", &[&format!("{}/.local/bin/uv", home_dir().display())]);
            let mut cmd = Command::new(&uv);
            cmd.args(["tool", "uninstall", &env.name]);
            match run_command_timeout(&mut cmd, Duration::from_secs(60)) {
                Ok(out) if out.status.success() => {
                    (true, format!("✓ uv tool '{}' desinstalado", env.name))
                }
                Ok(out) => {
                    let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
                    (
                        false,
                        format!(
                            "Error al desinstalar: {}",
                            err.lines().last().unwrap_or("falló")
                        ),
                    )
                }
                Err(e) => (false, format!("Error al desinstalar: {}", e)),
            }
        }
    }
}

pub fn clean_python_caches() -> (bool, String) {
    let mut parts = Vec::new();
    let uv = resolve_bin("uv", &[&format!("{}/.local/bin/uv", home_dir().display())]);
    let mut c_uv = Command::new(&uv);
    c_uv.args(["cache", "clean"]);
    if let Ok(out) = run_command_timeout(&mut c_uv, Duration::from_secs(60)) {
        if out.status.success() {
            parts.push("uv");
        }
    }
    let conda = resolve_bin("conda", &["/opt/miniconda3/bin/conda"]);
    let mut c_conda = Command::new(&conda);
    c_conda.args(["clean", "--all", "-y"]);
    if let Ok(out) = run_command_timeout(&mut c_conda, Duration::from_secs(90)) {
        if out.status.success() {
            parts.push("conda");
        }
    }
    if parts.is_empty() {
        (false, "No se pudieron limpiar cachés".into())
    } else {
        (true, format!("✓ Cachés limpiadas: {}", parts.join(" + ")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_pyvenv_and_badge() {
        let tmp = std::env::temp_dir().join(format!("sequoia_py_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        fs::create_dir_all(tmp.join(".venv")).unwrap();
        fs::write(
            tmp.join(".venv/pyvenv.cfg"),
            "home = /opt/homebrew/bin\nversion_info = 3.12.12.final.0\n",
        )
        .unwrap();
        assert_eq!(
            parse_pyvenv_cfg_version(&tmp.join(".venv/pyvenv.cfg")),
            Some("3.12.12".into())
        );
        assert_eq!(
            detect_project_python_badge(&tmp),
            Some("py · .venv 3.12".into())
        );

        let tmp2 = std::env::temp_dir().join(format!("sequoia_py_test2_{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp2);
        fs::create_dir_all(&tmp2).unwrap();
        fs::write(tmp2.join("pyproject.toml"), "[project]\nname = \"x\"\n").unwrap();
        assert_eq!(
            detect_project_python_badge(&tmp2),
            Some("py · uv/proj".into())
        );

        let _ = fs::remove_dir_all(&tmp);
        let _ = fs::remove_dir_all(&tmp2);
    }

    #[test]
    fn test_parse_conda_python_version() {
        let tmp = std::env::temp_dir().join(format!("sequoia_conda_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        fs::create_dir_all(tmp.join("conda-meta")).unwrap();
        fs::write(tmp.join("conda-meta/python-3.11.9-h1234_0.json"), "{}").unwrap();
        assert_eq!(parse_conda_python_version(&tmp), Some("3.11.9".into()));
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn test_discover_finds_conda_when_present() {
        let envs = discover_python_envs();
        if Path::new("/opt/miniconda3/envs").is_dir() {
            assert!(
                envs.iter().any(|e| e.kind == PyEnvKind::Conda),
                "expected at least one conda env"
            );
        }
    }
}
