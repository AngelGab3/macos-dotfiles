use crate::theme::FINDER_TAGS;
use chrono::{DateTime, Local};
use sequoia_core::config::scripts_dir;
use sequoia_core::macos::run_command_timeout;
use std::ffi::CString;
use std::fs;
use std::io::Cursor;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

const TAGS_XATTR: &[u8] = b"com.apple.metadata:_kMDItemUserTags\0";

fn bridge_bin() -> PathBuf {
    scripts_dir().join("sfinder").join("macos_bridge")
}

fn has_bridge() -> bool {
    let p = bridge_bin();
    p.is_file()
        && fs::metadata(&p)
            .map(|m| m.permissions().mode() & 0o111 != 0)
            .unwrap_or(false)
}

fn name_to_tag_color(name: &str) -> i32 {
    let low = name.trim().to_lowercase();
    for &(nm, code, _) in &FINDER_TAGS {
        if nm.to_lowercase() == low {
            return code;
        }
    }
    match low.as_str() {
        "red" => 6,
        "orange" => 7,
        "yellow" => 5,
        "green" => 2,
        "blue" => 4,
        "purple" => 3,
        "gray" | "grey" => 1,
        _ => 0,
    }
}

pub fn read_finder_tags(path: &Path) -> Vec<(String, i32)> {
    let Ok(cpath) = CString::new(path.as_os_str().as_bytes()) else {
        return Vec::new();
    };
    let xattr_name = TAGS_XATTR.as_ptr() as *const libc::c_char;

    #[cfg(target_os = "macos")]
    let size = unsafe { libc::getxattr(cpath.as_ptr(), xattr_name, std::ptr::null_mut(), 0, 0, 0) };
    #[cfg(not(target_os = "macos"))]
    let size: isize = -1;

    if size <= 0 || size > 65536 {
        return Vec::new();
    }

    let mut buf = vec![0u8; size as usize];
    #[cfg(target_os = "macos")]
    let got = unsafe {
        libc::getxattr(
            cpath.as_ptr(),
            xattr_name,
            buf.as_mut_ptr() as *mut libc::c_void,
            buf.len(),
            0,
            0,
        )
    };
    #[cfg(not(target_os = "macos"))]
    let got: isize = -1;

    if got <= 0 {
        return Vec::new();
    }
    buf.truncate(got as usize);

    let Ok(val) = plist::Value::from_reader(Cursor::new(&buf)) else {
        return Vec::new();
    };
    let Some(arr) = val.as_array() else {
        return Vec::new();
    };

    let mut out = Vec::new();
    for item in arr {
        let Some(s) = item.as_string() else {
            continue;
        };
        if let Some((nm, code_s)) = s.split_once('\n') {
            let nm_clean = nm.trim().to_string();
            let code = code_s
                .trim()
                .parse::<i32>()
                .unwrap_or_else(|_| name_to_tag_color(&nm_clean));
            out.push((nm_clean, code));
        } else {
            let nm_clean = s.trim().to_string();
            if !nm_clean.is_empty() {
                let code = name_to_tag_color(&nm_clean);
                out.push((nm_clean, code));
            }
        }
    }
    out
}

pub fn write_finder_tags(path: &Path, tags: &[(String, i32)]) -> (bool, String) {
    let Ok(cpath) = CString::new(path.as_os_str().as_bytes()) else {
        return (false, "Ruta inválida".to_string());
    };
    let xattr_name = TAGS_XATTR.as_ptr() as *const libc::c_char;

    if tags.is_empty() {
        #[cfg(target_os = "macos")]
        unsafe {
            libc::removexattr(cpath.as_ptr(), xattr_name, 0);
        }
        return (true, "Etiquetas eliminadas".to_string());
    }

    let encoded: Vec<plist::Value> = tags
        .iter()
        .filter(|(nm, _)| !nm.is_empty())
        .map(|(nm, code)| plist::Value::String(format!("{}\n{}", nm, code)))
        .collect();
    let val = plist::Value::Array(encoded);
    let mut bytes = Vec::new();
    if plist::to_writer_binary(&mut bytes, &val).is_err() {
        return (false, "Error serializando etiquetas".to_string());
    }

    #[cfg(target_os = "macos")]
    let rc = unsafe {
        libc::setxattr(
            cpath.as_ptr(),
            xattr_name,
            bytes.as_ptr() as *const libc::c_void,
            bytes.len(),
            0,
            0,
        )
    };
    #[cfg(not(target_os = "macos"))]
    let rc = -1;

    if rc != 0 {
        (false, "No se pudieron guardar las etiquetas".to_string())
    } else {
        (true, "Etiquetas actualizadas".to_string())
    }
}

pub fn toggle_finder_tag(
    path: &Path,
    name: &str,
    color_idx: i32,
) -> (bool, bool, Vec<(String, i32)>) {
    let mut cur = read_finder_tags(path);
    let match_idx = cur.iter().position(|(nm, code)| {
        nm.to_lowercase() == name.to_lowercase() || (color_idx > 0 && *code == color_idx)
    });
    let added = if let Some(idx) = match_idx {
        cur.remove(idx);
        false
    } else {
        cur.push((name.to_string(), color_idx));
        true
    };
    let (ok, _) = write_finder_tags(path, &cur);
    (ok, added, cur)
}

// ── Native Swift bridge wrappers ────────────────────────────────────────────
fn spawn_detached(mut cmd: Command) -> std::io::Result<()> {
    cmd.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    unsafe {
        cmd.pre_exec(|| {
            libc::setsid();
            Ok(())
        });
    }
    cmd.spawn().map(|_| ())
}

pub fn share_airdrop(paths: &[PathBuf]) -> (bool, String) {
    let valid: Vec<&PathBuf> = paths.iter().filter(|p| p.exists()).collect();
    if valid.is_empty() {
        return (false, "No hay archivos válidos".to_string());
    }
    if !has_bridge() {
        return (false, "Falta compilar macos_bridge".to_string());
    }
    let mut cmd = Command::new(bridge_bin());
    cmd.arg("airdrop");
    for p in &valid {
        cmd.arg(p);
    }
    match spawn_detached(cmd) {
        Ok(()) => {
            let label = if valid.len() == 1 {
                valid[0]
                    .file_name()
                    .map(|s| s.to_string_lossy().into_owned())
                    .unwrap_or_default()
            } else {
                format!("{} elementos", valid.len())
            };
            (true, format!("Abriendo AirDrop: {}", label))
        }
        Err(e) => (false, format!("AirDrop falló: {}", e)),
    }
}

pub fn share_menu(paths: &[PathBuf]) -> (bool, String) {
    let valid: Vec<&PathBuf> = paths.iter().filter(|p| p.exists()).collect();
    if valid.is_empty() {
        return (false, "No hay archivos válidos".to_string());
    }
    if !has_bridge() {
        return (false, "Falta compilar macos_bridge".to_string());
    }
    let mut cmd = Command::new(bridge_bin());
    cmd.arg("share");
    for p in &valid {
        cmd.arg(p);
    }
    match spawn_detached(cmd) {
        Ok(()) => (true, "Abriendo menú Compartir…".to_string()),
        Err(e) => (false, format!("Compartir falló: {}", e)),
    }
}

#[derive(Debug, Clone)]
pub struct OpenWithApp {
    pub name: String,
    pub path: String,
    pub is_default: bool,
}

pub fn list_open_with_apps(path: &Path) -> Vec<OpenWithApp> {
    if !has_bridge() || !path.exists() {
        return Vec::new();
    }
    let mut cmd = Command::new(bridge_bin());
    cmd.arg("apps").arg(path);
    let Ok(out) = run_command_timeout(&mut cmd, Duration::from_secs(4)) else {
        return Vec::new();
    };
    if !out.status.success() {
        return Vec::new();
    }
    let Ok(serde_json::Value::Array(arr)) = serde_json::from_slice(&out.stdout) else {
        return Vec::new();
    };
    let mut res = Vec::new();
    for item in arr {
        let Some(obj) = item.as_object() else {
            continue;
        };
        let Some(name) = obj.get("name").and_then(|v| v.as_str()) else {
            continue;
        };
        let Some(ap) = obj.get("path").and_then(|v| v.as_str()) else {
            continue;
        };
        if name.is_empty() || ap.is_empty() {
            continue;
        }
        let is_default = obj
            .get("default")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        res.push(OpenWithApp {
            name: name.to_string(),
            path: ap.to_string(),
            is_default,
        });
    }
    res
}

pub fn open_with_app(path: &Path, app_path: &str) {
    let _ = Command::new("open")
        .args(["-a", app_path])
        .arg(path)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
}

pub fn copy_files_to_macos_clipboard(paths: &[PathBuf]) -> (bool, String) {
    let valid: Vec<&PathBuf> = paths.iter().filter(|p| p.exists()).collect();
    if valid.is_empty() {
        return (false, "No hay archivos válidos".to_string());
    }
    if !has_bridge() {
        return (false, "Falta compilar macos_bridge".to_string());
    }
    let mut cmd = Command::new(bridge_bin());
    cmd.arg("copy-files");
    for p in &valid {
        cmd.arg(p);
    }
    match run_command_timeout(&mut cmd, Duration::from_secs(4)) {
        Ok(o) if o.status.success() => {
            let label = if valid.len() == 1 {
                valid[0]
                    .file_name()
                    .map(|s| s.to_string_lossy().into_owned())
                    .unwrap_or_default()
            } else {
                format!("{} archivos", valid.len())
            };
            (true, format!("✓ Copiado para Cmd+V: {}", label))
        }
        Ok(_) => (false, "No se pudo copiar al portapapeles".to_string()),
        Err(e) => (false, format!("Error de portapapeles: {}", e)),
    }
}

// ── Duplicate / Archive / Alias / Info ──────────────────────────────────────
pub fn copy_dir_recursive(src: &Path, dst: &Path) -> std::io::Result<()> {
    fs::create_dir_all(dst)?;
    for entry in fs::read_dir(src)? {
        let entry = entry?;
        let ty = entry.file_type()?;
        let dst_path = dst.join(entry.file_name());
        if ty.is_symlink() {
            let target = fs::read_link(entry.path())?;
            std::os::unix::fs::symlink(target, dst_path)?;
        } else if ty.is_dir() {
            copy_dir_recursive(&entry.path(), &dst_path)?;
        } else {
            fs::copy(entry.path(), dst_path)?;
        }
    }
    Ok(())
}

fn unique_duplicate_path(src: &Path) -> PathBuf {
    let is_sym = src.is_symlink();
    let is_dir = src.is_dir() && !is_sym;
    let parent = src.parent().unwrap_or_else(|| Path::new("."));
    let (stem, suffix) = if is_dir {
        (
            src.file_name()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default(),
            String::new(),
        )
    } else {
        let st = src
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        let ex = src
            .extension()
            .map(|s| format!(".{}", s.to_string_lossy()))
            .unwrap_or_default();
        (st, ex)
    };
    let cand = parent.join(format!("{} copia{}", stem, suffix));
    if !cand.exists() && !cand.is_symlink() {
        return cand;
    }
    for i in 2..200 {
        let cand = parent.join(format!("{} copia {}{}", stem, i, suffix));
        if !cand.exists() && !cand.is_symlink() {
            return cand;
        }
    }
    parent.join(format!("{}_copia{}", stem, suffix))
}

pub fn duplicate_items(paths: &[PathBuf]) -> (bool, String, Option<PathBuf>) {
    let valid: Vec<&PathBuf> = paths
        .iter()
        .filter(|p| p.exists() || p.is_symlink())
        .collect();
    if valid.is_empty() {
        return (false, "No hay elementos para duplicar".to_string(), None);
    }
    let mut done = 0usize;
    let mut last: Option<PathBuf> = None;
    for src in valid {
        let dest = unique_duplicate_path(src);
        let res = if src.is_symlink() {
            fs::read_link(src).and_then(|t| std::os::unix::fs::symlink(t, &dest))
        } else if src.is_dir() {
            copy_dir_recursive(src, &dest)
        } else {
            fs::copy(src, &dest).map(|_| ())
        };
        if res.is_ok() {
            done += 1;
            last = Some(dest);
        }
    }
    if done == 0 {
        return (false, "No se pudo duplicar".to_string(), None);
    }
    let msg = if done == 1 {
        let nm = last
            .as_ref()
            .and_then(|p| p.file_name())
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        format!("✓ Duplicado: {}", nm)
    } else {
        format!("✓ Duplicados: {}", done)
    };
    (true, msg, last)
}

const TAR_SUFFIXES: &[&str] = &[
    ".tar.gz",
    ".tgz",
    ".tar.xz",
    ".txz",
    ".tar.bz2",
    ".tbz2",
    ".tar",
];

pub fn is_archive(path: &Path) -> bool {
    let low = path
        .file_name()
        .map(|s| s.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    low.ends_with(".zip") || TAR_SUFFIXES.iter().any(|s| low.ends_with(s))
}

pub fn compress_or_extract(paths: &[PathBuf], cwd: &Path) -> (bool, String, Option<PathBuf>) {
    let valid: Vec<&PathBuf> = paths.iter().filter(|p| p.exists()).collect();
    if valid.is_empty() {
        return (false, "No hay elementos válidos".to_string(), None);
    }

    if valid.len() == 1 && valid[0].is_file() && is_archive(valid[0]) {
        let arc = valid[0];
        let name = arc
            .file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        let low = name.to_lowercase();
        let mut stem = name.clone();
        for suf in std::iter::once(&".zip").chain(TAR_SUFFIXES.iter()) {
            if low.ends_with(*suf) {
                stem = name[..name.len() - suf.len()].to_string();
                break;
            }
        }
        let mut dest_dir = cwd.join(&stem);
        let mut idx = 2;
        while dest_dir.exists() {
            dest_dir = cwd.join(format!("{} {}", stem, idx));
            idx += 1;
        }
        if let Err(e) = fs::create_dir_all(&dest_dir) {
            return (false, format!("Error al descomprimir: {}", e), None);
        }
        let mut cmd = if low.ends_with(".zip") {
            let mut c = Command::new("/usr/bin/ditto");
            c.args(["-x", "-k"]).arg(arc).arg(&dest_dir);
            c
        } else {
            let mut c = Command::new("/usr/bin/tar");
            c.arg("-xf").arg(arc).arg("-C").arg(&dest_dir);
            c
        };
        let proc = run_command_timeout(&mut cmd, Duration::from_secs(60));
        match proc {
            Ok(p) if p.status.success() => {
                let dname = dest_dir
                    .file_name()
                    .map(|s| s.to_string_lossy().into_owned())
                    .unwrap_or_default();
                return (true, format!("✓ Descomprimido en {}/", dname), Some(dest_dir));
            }
            Ok(p) => {
                let _ = fs::remove_dir_all(&dest_dir);
                let err = String::from_utf8_lossy(&p.stderr);
                let last = err.trim().lines().last().unwrap_or("error");
                return (
                    false,
                    format!(
                        "Error al descomprimir: {}",
                        last.chars().take(60).collect::<String>()
                    ),
                    None,
                );
            }
            Err(e) => {
                let _ = fs::remove_dir_all(&dest_dir);
                return (false, format!("Error al descomprimir: {}", e), None);
            }
        }
    }

    if valid.len() == 1 {
        let src = valid[0];
        let base = if src.is_dir() {
            src.file_name()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_else(|| "Archivo".to_string())
        } else {
            src.file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_else(|| "Archivo".to_string())
        };
        let mut out_zip = cwd.join(format!("{}.zip", base));
        let mut i = 2;
        while out_zip.exists() {
            out_zip = cwd.join(format!("{} {}.zip", base, i));
            i += 1;
        }
        let mut zcmd = Command::new("/usr/bin/ditto");
        zcmd.args(["-c", "-k", "--sequesterRsrc", "--keepParent"])
            .arg(src)
            .arg(&out_zip);
        match run_command_timeout(&mut zcmd, Duration::from_secs(60)) {
            Ok(p) if p.status.success() => {
                let nm = out_zip
                    .file_name()
                    .map(|s| s.to_string_lossy().into_owned())
                    .unwrap_or_default();
                return (true, format!("✓ Comprimido: {}", nm), Some(out_zip));
            }
            Ok(p) => {
                let err = String::from_utf8_lossy(&p.stderr);
                let last = err.trim().lines().last().unwrap_or("error");
                return (
                    false,
                    format!(
                        "Error al comprimir: {}",
                        last.chars().take(60).collect::<String>()
                    ),
                    None,
                );
            }
            Err(e) => return (false, format!("Error al comprimir: {}", e), None),
        }
    }

    let mut out_zip = cwd.join("Archivo.zip");
    let mut i = 2;
    while out_zip.exists() {
        out_zip = cwd.join(format!("Archivo {}.zip", i));
        i += 1;
    }
    let same_parent = valid.iter().all(|p| p.parent() == Some(cwd));
    let mut cmd = Command::new("/usr/bin/zip");
    cmd.args(["-r", "-q"]).arg(&out_zip);
    if same_parent {
        cmd.current_dir(cwd);
        for p in &valid {
            if let Some(nm) = p.file_name() {
                cmd.arg(nm);
            }
        }
    } else {
        for p in &valid {
            cmd.arg(p);
        }
    }
    match run_command_timeout(&mut cmd, Duration::from_secs(60)) {
        Ok(p) if p.status.success() => {
            let nm = out_zip
                .file_name()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default();
            (true, format!("✓ Comprimido: {}", nm), Some(out_zip))
        }
        Ok(_) => (false, "Error al comprimir selección".to_string(), None),
        Err(e) => (false, format!("Error al comprimir: {}", e), None),
    }
}

pub fn create_symlink(target: &Path, link_name: Option<&str>) -> (bool, String, Option<PathBuf>) {
    if !target.exists() && !target.is_symlink() {
        return (false, "El origen no existe".to_string(), None);
    }
    let parent = target.parent().unwrap_or_else(|| Path::new("."));
    let orig_name = target
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let base = link_name
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| format!("{} alias", orig_name));
    let mut dest = parent.join(&base);
    let mut i = 2;
    while dest.exists() || dest.is_symlink() {
        dest = parent.join(format!("{} {}", base, i));
        i += 1;
    }
    let resolved = fs::canonicalize(target).unwrap_or_else(|_| target.to_path_buf());
    match std::os::unix::fs::symlink(resolved, &dest) {
        Ok(()) => {
            let nm = dest
                .file_name()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default();
            (true, format!("✓ Alias creado: {}", nm), Some(dest))
        }
        Err(e) => (false, format!("Error al crear alias: {}", e), None),
    }
}

fn fmt_dt_full(secs: i64) -> String {
    DateTime::from_timestamp(secs, 0)
        .map(|dt| dt.with_timezone(&Local).format("%d/%m/%Y %H:%M:%S").to_string())
        .unwrap_or_else(|| "—".to_string())
}

fn fmt_thousands(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::with_capacity(s.len() + s.len() / 3);
    for (i, ch) in s.chars().rev().enumerate() {
        if i > 0 && i % 3 == 0 {
            out.push(',');
        }
        out.push(ch);
    }
    out.chars().rev().collect()
}

fn format_mode_rwx(mode: u32) -> String {
    let ftype = match mode & libc::S_IFMT as u32 {
        x if x == libc::S_IFDIR as u32 => 'd',
        x if x == libc::S_IFLNK as u32 => 'l',
        _ => '-',
    };
    let bits = [
        (0o400, 'r'),
        (0o200, 'w'),
        (0o100, 'x'),
        (0o040, 'r'),
        (0o020, 'w'),
        (0o010, 'x'),
        (0o004, 'r'),
        (0o002, 'w'),
        (0o001, 'x'),
    ];
    let mut s = String::with_capacity(10);
    s.push(ftype);
    for (mask, ch) in bits {
        s.push(if mode & mask != 0 { ch } else { '-' });
    }
    s
}

fn dir_size_du(path: &Path) -> String {
    let mut cmd = Command::new("/usr/bin/du");
    cmd.args(["-sh"]).arg(path);
    if let Ok(p) = run_command_timeout(&mut cmd, Duration::from_secs(6)) {
        if p.status.success() {
            let txt = String::from_utf8_lossy(&p.stdout);
            if let Some(first) = txt.split_whitespace().next() {
                return first.to_string();
            }
        }
    }
    "—".to_string()
}

pub fn get_item_info(path: &Path, compute_dir_size: bool) -> Vec<(String, String)> {
    let name = path
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.to_string_lossy().into_owned());
    let mut rows = vec![("Nombre".to_string(), name)];

    let lst = match fs::symlink_metadata(path) {
        Ok(m) => m,
        Err(e) => {
            rows.push(("Error".to_string(), e.to_string()));
            return rows;
        }
    };
    let is_sym = lst.file_type().is_symlink();
    let st = if is_sym {
        fs::metadata(path).unwrap_or(lst)
    } else {
        lst
    };
    let is_dir = st.is_dir();

    if is_dir {
        rows.push(("Tipo".to_string(), "Carpeta".to_string()));
        rows.push((
            "Tamaño".to_string(),
            if compute_dir_size {
                dir_size_du(path)
            } else {
                "calculando…".to_string()
            },
        ));
    } else {
        let ext = path
            .extension()
            .map(|s| s.to_string_lossy().to_uppercase())
            .unwrap_or_else(|| "Sin extensión".to_string());
        rows.push(("Tipo".to_string(), format!("Archivo ({})", ext)));
        let sz = st.len();
        let human = if sz >= 1024 * 1024 {
            format!("{:.2} MB ({} bytes)", sz as f64 / (1024.0 * 1024.0), fmt_thousands(sz))
        } else if sz >= 1024 {
            format!("{:.1} KB ({} bytes)", sz as f64 / 1024.0, fmt_thousands(sz))
        } else {
            format!("{} bytes", fmt_thousands(sz))
        };
        rows.push(("Tamaño".to_string(), human));
    }

    rows.push(("Ruta".to_string(), path.to_string_lossy().into_owned()));
    if is_sym {
        if let Ok(link) = fs::read_link(path) {
            rows.push(("Enlace a".to_string(), link.to_string_lossy().into_owned()));
        }
    }

    let mode = st.mode();
    rows.push((
        "Permisos".to_string(),
        format!("{} ({:o})", format_mode_rwx(mode), mode & 0o7777),
    ));
    if let Ok(created) = st.created() {
        if let Ok(dur) = created.duration_since(std::time::UNIX_EPOCH) {
            rows.push(("Creado".to_string(), fmt_dt_full(dur.as_secs() as i64)));
        }
    }
    rows.push(("Modificado".to_string(), fmt_dt_full(st.mtime())));

    let tags = read_finder_tags(path);
    if tags.is_empty() {
        rows.push(("Etiquetas".to_string(), "Ninguna".to_string()));
    } else {
        let joined: Vec<String> = tags.into_iter().map(|(nm, _)| nm).collect();
        rows.push(("Etiquetas".to_string(), joined.join(", ")));
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn tmp_dir(tag: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = PathBuf::from(format!("/tmp/sequoia_finder_test_{}_{}", tag, nanos));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn test_finder_tags_xattr_roundtrip() {
        let dir = tmp_dir("tags");
        let file = dir.join("sample.txt");
        fs::write(&file, "hola").unwrap();

        assert!(read_finder_tags(&file).is_empty());

        let (ok, added, tags) = toggle_finder_tag(&file, "Rojo", 6);
        assert!(ok && added);
        assert_eq!(tags, vec![("Rojo".to_string(), 6)]);
        assert_eq!(read_finder_tags(&file), vec![("Rojo".to_string(), 6)]);

        let (ok2, added2, tags2) = toggle_finder_tag(&file, "Verde", 2);
        assert!(ok2 && added2);
        assert_eq!(tags2.len(), 2);

        let (ok3, added3, tags3) = toggle_finder_tag(&file, "Rojo", 6);
        assert!(ok3 && !added3);
        assert_eq!(tags3, vec![("Verde".to_string(), 2)]);

        let (ok4, _) = write_finder_tags(&file, &[]);
        assert!(ok4);
        assert!(read_finder_tags(&file).is_empty());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_duplicate_zip_extract_symlink_info() {
        let dir = tmp_dir("ops");
        let f = dir.join("doc.txt");
        fs::write(&f, "contenido de prueba").unwrap();

        // Duplicate
        let (ok, _, dup) = duplicate_items(std::slice::from_ref(&f));
        assert!(ok);
        let dup = dup.unwrap();
        assert!(dup.is_file());
        assert_eq!(fs::read_to_string(&dup).unwrap(), "contenido de prueba");

        // Symlink alias
        let (ok_a, _, alias) = create_symlink(&f, None);
        assert!(ok_a);
        let alias = alias.unwrap();
        assert!(alias.is_symlink());

        // Compress single file -> .zip, then extract
        let (ok_z, _, zip_path) = compress_or_extract(std::slice::from_ref(&f), &dir);
        assert!(ok_z);
        let zip_path = zip_path.unwrap();
        assert!(zip_path.is_file() && is_archive(&zip_path));

        let (ok_u, _, ext_dir) = compress_or_extract(std::slice::from_ref(&zip_path), &dir);
        assert!(ok_u);
        assert!(ext_dir.unwrap().is_dir());

        // Info rows
        let rows = get_item_info(&f, false);
        assert!(rows.iter().any(|(k, v)| k == "Nombre" && v == "doc.txt"));
        assert!(rows.iter().any(|(k, _)| k == "Permisos"));
        assert!(rows.iter().any(|(k, v)| k == "Etiquetas" && v == "Ninguna"));

        let _ = fs::remove_dir_all(&dir);
    }
}
