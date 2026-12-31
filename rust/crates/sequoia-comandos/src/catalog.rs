use sequoia_core::config::{expand_path, home_dir};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;

pub const BASE_CATEGORIES: &[&str] = &[
    "Ventanas",
    "Terminal",
    "Archivos",
    "Mi Mac",
    "IA & Git",
    "Notas & Nvim",
    "macOS",
    "Python & C",
];
pub const CUSTOM_CATEGORY: &str = "Personal";
pub const ALL_CATEGORY: &str = "Todos";

pub fn short_cat(cat: &str) -> String {
    cat.replace("Notas & Nvim", "Notas")
        .replace("Python & C", "Py & C")
}

#[derive(Debug, Clone)]
pub struct Item {
    pub category: String,
    pub keys: String,
    pub title: String,
    pub desc: String,
    pub note: String,
    pub kind: String, // "shortcut" | "cmd" | "prompt"
    pub run_cmd: String,
    pub copy_text: String,
    pub background: bool,
    pub pause: bool,
    pub prompt_label: String,
    pub custom: bool,
    pub example: String,
    pub output: String,
}

impl Item {
    fn new(category: &str, keys: &str, title: &str, desc: &str) -> Self {
        Self {
            category: category.to_string(),
            keys: keys.to_string(),
            title: title.to_string(),
            desc: desc.to_string(),
            note: String::new(),
            kind: "shortcut".to_string(),
            run_cmd: String::new(),
            copy_text: String::new(),
            background: false,
            pause: false,
            prompt_label: String::new(),
            custom: false,
            example: String::new(),
            output: String::new(),
        }
    }
    fn note(mut self, s: &str) -> Self {
        self.note = s.to_string();
        self
    }
    fn kind(mut self, s: &str) -> Self {
        self.kind = s.to_string();
        self
    }
    fn run(mut self, s: &str) -> Self {
        self.run_cmd = s.to_string();
        self
    }
    fn copy(mut self, s: &str) -> Self {
        self.copy_text = s.to_string();
        self
    }
    fn bg(mut self) -> Self {
        self.background = true;
        self
    }
    fn pause(mut self) -> Self {
        self.pause = true;
        self
    }
    fn prompt(mut self, s: &str) -> Self {
        self.prompt_label = s.to_string();
        self
    }
    fn example(mut self, ex: &str, out: &str) -> Self {
        self.example = ex.to_string();
        self.output = out.to_string();
        self
    }

    pub fn text_to_copy(&self) -> &str {
        if !self.example.is_empty() && self.kind != "cmd" {
            return &self.example;
        }
        if !self.copy_text.is_empty() {
            return &self.copy_text;
        }
        if !self.run_cmd.is_empty() && !self.run_cmd.contains("{arg}") {
            return &self.run_cmd;
        }
        &self.keys
    }

    pub fn action_hint(&self) -> &'static str {
        if self.kind == "cmd" {
            "Enter: ejecutar · c: copiar"
        } else if self.kind == "prompt" {
            "Enter: pedir dato y ejecutar · c: copiar"
        } else if !self.example.is_empty() {
            "Enter / c: copiar ejemplo"
        } else {
            "Enter / c: copiar atajo"
        }
    }
}

#[derive(Serialize, Deserialize)]
struct CustomEntry {
    #[serde(default)]
    category: String,
    #[serde(default)]
    keys: String,
    #[serde(default)]
    title: String,
    #[serde(default)]
    desc: String,
    #[serde(default)]
    note: String,
    #[serde(default)]
    cmd: String,
    #[serde(default)]
    kind: String,
}

pub fn custom_file_path() -> PathBuf {
    if let Ok(ov) = std::env::var("COMANDOS_CUSTOM_FILE") {
        if !ov.is_empty() {
            return expand_path(&ov);
        }
    }
    home_dir()
        .join(".config")
        .join("comandos")
        .join("custom.json")
}

pub fn load_custom_items() -> Vec<Item> {
    let path = custom_file_path();
    let Ok(raw) = fs::read_to_string(&path) else {
        return Vec::new();
    };
    let Ok(entries) = serde_json::from_str::<Vec<CustomEntry>>(&raw) else {
        return Vec::new();
    };
    let mut items = Vec::new();
    for e in entries {
        let keys = e.keys.trim().to_string();
        let title = e.title.trim().to_string();
        if keys.is_empty() || title.is_empty() {
            continue;
        }
        let cmd = e.cmd.trim().to_string();
        let kind = match e.kind.trim() {
            "shortcut" | "cmd" | "prompt" => e.kind.trim().to_string(),
            _ => {
                if !cmd.is_empty() {
                    "cmd".to_string()
                } else {
                    "shortcut".to_string()
                }
            }
        };
        let cat = if e.category.trim().is_empty() {
            CUSTOM_CATEGORY.to_string()
        } else {
            e.category.trim().to_string()
        };
        let desc = if e.desc.trim().is_empty() {
            title.clone()
        } else {
            e.desc.trim().to_string()
        };
        let note = if e.note.trim().is_empty() {
            "Comando personalizado".to_string()
        } else {
            e.note.trim().to_string()
        };
        items.push(Item {
            category: cat,
            keys: keys.clone(),
            title,
            desc,
            note,
            kind,
            copy_text: if !cmd.is_empty() { cmd.clone() } else { keys },
            pause: !cmd.is_empty(),
            run_cmd: cmd,
            background: false,
            prompt_label: String::new(),
            custom: true,
            example: String::new(),
            output: String::new(),
        });
    }
    items
}

pub fn save_custom_items(all_items: &[Item]) -> (bool, String) {
    let path = custom_file_path();
    let custom_data: Vec<CustomEntry> = all_items
        .iter()
        .filter(|it| it.custom)
        .map(|it| CustomEntry {
            category: it.category.clone(),
            keys: it.keys.clone(),
            title: it.title.clone(),
            desc: it.desc.clone(),
            note: it.note.clone(),
            cmd: it.run_cmd.clone(),
            kind: it.kind.clone(),
        })
        .collect();
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    match serde_json::to_string_pretty(&custom_data) {
        Ok(pretty) => match fs::write(&path, format!("{}\n", pretty)) {
            Ok(()) => (true, format!("Guardado en {}", path.display())),
            Err(e) => (false, format!("Error al guardar: {}", e)),
        },
        Err(e) => (false, format!("Error al guardar: {}", e)),
    }
}

pub fn build_catalog() -> Vec<Item> {
    let mut items = vec![
        // ── Ventanas (AeroSpace) ─────────────────────────────────────────
        Item::new(
            "Ventanas",
            "Alt + /",
            "Dividir / rotar pantalla",
            "Alterna la orientación de las ventanas (tiles horizontal ↔ vertical).",
        )
        .note("En teclado Latin American, AeroSpace alt-slash suele ser Option + tecla - (junto a .)."),
        Item::new(
            "Ventanas",
            "Alt + ,",
            "Modo acordeón (apilar)",
            "Alterna el layout acordeón horizontal ↔ vertical para apilar ventanas.",
        ),
        Item::new(
            "Ventanas",
            "Alt + Space",
            "Flotante / tiling",
            "Alterna la ventana activa entre modo flotante y mosaico automático.",
        ),
        Item::new(
            "Ventanas",
            "Alt + F",
            "Pantalla completa",
            "Expande o restaura la ventana activa en fullscreen de AeroSpace.",
        ),
        Item::new(
            "Ventanas",
            "Alt + H / J / K / L",
            "Mover foco entre ventanas",
            "Cambia el foco a izquierda (H), abajo (J), arriba (K) o derecha (L).",
        )
        .note("Estilo Vim. AeroSpace está activo en tu sesión actual."),
        Item::new(
            "Ventanas",
            "Alt + Shift + H/J/K/L",
            "Mover ventana activa",
            "Reubica la ventana actual en la cuadrícula hacia la dirección indicada.",
        ),
        Item::new(
            "Ventanas",
            "Alt + 1..9 / 0",
            "Cambiar de workspace",
            "Salta al espacio de trabajo 1..9 (el 0 corresponde al workspace 10).",
        ),
        Item::new(
            "Ventanas",
            "Alt + Shift + 1..9 / 0",
            "Enviar ventana a workspace",
            "Mueve la ventana activa al workspace 1..10.",
        ),
        Item::new(
            "Mi Mac",
            "Alt + Shift + N",
            "Nota rápida (Overlay)",
            "Captura una nota, tarea o fórmula LaTeX directo a tu nota diaria de hoy.",
        )
        .kind("cmd")
        .run("$HOME/Scripts/widgets/actions.sh quick-note")
        .bg(),
        Item::new(
            "Mi Mac",
            "aspire-ssh",
            "Aspire SSH (tesla@Aspire)",
            "Abre una terminal Kitty conectada por SSH a tu Acer Aspire (LAN o Tailscale).",
        )
        .kind("cmd")
        .run("$HOME/Scripts/widgets/actions.sh aspire-ssh")
        .bg(),
        Item::new(
            "Mi Mac",
            "aspire-screen",
            "Pantalla Aspire (Monitor)",
            "Activa o detiene la Acer Aspire como monitor secundario (BetterDisplay + Sunshine + Moonlight).",
        )
        .kind("cmd")
        .run("$HOME/Scripts/widgets/actions.sh aspire-screen-toggle")
        .bg(),
        Item::new(
            "Mi Mac",
            "Alt + Z",
            "Focus Mode integral",
            "Activa/desactiva Pomodoro + Chrome Lock + Caffeinate y pausa animaciones.",
        )
        .kind("cmd")
        .run("$HOME/Scripts/widgets/actions.sh focus-toggle")
        .bg(),
        Item::new(
            "Mi Mac",
            "Alt + P",
            "Showcase Mode (Privacidad)",
            "Oculta WhatsApp, calendario, tareas e IP real con datos demo limpios.",
        )
        .kind("cmd")
        .run("$HOME/Scripts/widgets/actions.sh showcase-toggle")
        .bg(),
        Item::new(
            "Mi Mac",
            "Alt + T",
            "Rotar tema curado",
            "Alterna entre Sequoia Light, Bohr Noir, Nordic Chalk y Everforest.",
        )
        .kind("cmd")
        .run("$HOME/Scripts/widgets/actions.sh theme-cycle")
        .bg(),
        Item::new(
            "Mi Mac",
            "Alt + O",
            "Modo silencioso (DND)",
            "Silencia avisos de Dynamic Island y micro-sonidos de la interfaz.",
        )
        .kind("cmd")
        .run("$HOME/Scripts/widgets/actions.sh quiet-toggle")
        .bg(),
        Item::new(
            "Mi Mac",
            "Alt + C",
            "Historial de portapapeles",
            "Abre el historial de portapapeles en Raycast.",
        )
        .kind("cmd")
        .run("$HOME/Scripts/widgets/actions.sh clip-history")
        .bg(),
        Item::new(
            "Mi Mac",
            "doctor",
            "Sequoia Doctor (Diagnóstico)",
            "Verifica symlinks, daemons, puertos, temas, fuentes y binarios Rust.",
        )
        .kind("cmd")
        .run("$HOME/Scripts/bin/sequoia-doctor")
        .pause(),
        Item::new(
            "Ventanas",
            "Alt + R → h/j/k/l",
            "Redimensionar ventana",
            "Entra en modo resize (±50 px con h/j/k/l). Pulsa Enter o Esc para salir.",
        ),
        Item::new(
            "Ventanas",
            "Alt + Shift + C",
            "Recargar AeroSpace",
            "Ejecuta `aerospace reload-config` tras editar aerospace.toml.",
        )
        .kind("cmd")
        .run("aerospace reload-config")
        .bg(),
        Item::new(
            "Ventanas",
            "Alt + Enter",
            "Abrir nueva Kitty",
            "Lanza una nueva ventana independiente de la terminal Kitty.",
        )
        .kind("cmd")
        .run("$HOME/Scripts/kitty_win.sh")
        .bg(),
        Item::new(
            "Ventanas",
            "Alt + E",
            "Abrir Sequoia Finder en ~",
            "Abre tu Finder TUI nativo en Rust (tarjetas, Git push, Neovim, PDF y LaTeX en vivo).",
        )
        .note("En Zsh también puedes usar `f` para hacer cd a la carpeta al salir.")
        .kind("cmd")
        .run("$HOME/Scripts/kitty_win.sh --title Finder -o remember_window_size=no -o initial_window_width=136c -o initial_window_height=38c $HOME/Scripts/bin/sequoia-finder ~")
        .bg(),
        Item::new(
            "Ventanas",
            "Alt + A",
            "Abrir Comandos (este panel)",
            "Abre este programa en una ventana flotante de Kitty desde cualquier app.",
        )
        .note("Configurado en ~/.config/aerospace/aerospace.toml."),
        // ── Terminal (Kitty + Zsh + fzf + zoxide) ────────────────────────
        Item::new(
            "Terminal",
            "Cmd + Enter",
            "Dividir terminal (Kitty)",
            "Abre un nuevo split/panel dentro de la pestaña actual de Kitty.",
        ),
        Item::new(
            "Terminal",
            "Cmd + W",
            "Cerrar split o ventana Kitty",
            "Cierra el panel dividido actual; si es el último, cierra la ventana.",
        ),
        Item::new(
            "Terminal",
            "Cmd + ] / [",
            "Cambiar entre splits",
            "Mueve el foco al panel dividido siguiente (]) o anterior ([) en Kitty.",
        ),
        Item::new(
            "Terminal",
            "Cmd + T",
            "Nueva pestaña en Kitty",
            "Crea una nueva pestaña en la misma ventana de terminal.",
        ),
        Item::new(
            "Terminal",
            "Cmd + Shift + ] / [",
            "Cambiar de pestaña Kitty",
            "Alterna entre pestañas abiertas hacia adelante o atrás.",
        ),
        Item::new(
            "Terminal",
            "Cmd + + / - / 0",
            "Zoom de fuente en Kitty",
            "Aumenta (+), reduce (-) o restablece (0) el tamaño de letra (base: 15pt).",
        ),
        Item::new(
            "Terminal",
            "Ctrl + R",
            "Buscar historial (fzf)",
            "Busca comandos anteriores de forma difusa con fzf integrado en Zsh.",
        ),
        Item::new(
            "Terminal",
            "Ctrl + T",
            "Buscar archivo e insertar",
            "Abre fzf para elegir un archivo e inserta su ruta en la línea actual.",
        ),
        Item::new(
            "Terminal",
            "Alt (izq) + C",
            "Buscar carpeta y cd (fzf)",
            "Busca una subcarpeta con fzf y entra en ella automáticamente.",
        )
        .note("Usa Option IZQUIERDO (kitty.conf tiene macos_option_as_alt left)."),
        Item::new(
            "Terminal",
            "z <nombre>",
            "Saltar a carpeta frecuente",
            "Navega rápido usando zoxide. Ejemplos: `z linux`, `z notes`, `z scripts`.",
        )
        .copy("z "),
        Item::new(
            "Terminal",
            "Ctrl + L",
            "Limpiar pantalla",
            "Limpia la salida visible de la terminal sin borrar el historial.",
        ),
        Item::new(
            "Terminal",
            "Ctrl + A / E",
            "Inicio / final de línea",
            "Mueve el cursor al principio (Ctrl+A) o final (Ctrl+E) del comando.",
        ),
        Item::new(
            "Terminal",
            "Ctrl + U / W",
            "Borrar línea / palabra",
            "Ctrl+U borra hasta el inicio; Ctrl+W borra la palabra anterior.",
        ),
        // ── Archivos (Zsh + Finder) ──────────────────────────────────────
        Item::new(
            "Archivos",
            "f / finder",
            "Abrir Sequoia Finder en la carpeta actual",
            "Abre tu Finder TUI personalizado (tarjetas, Git push, Neovim, PDF y LaTeX en vivo).",
        )
        .note("Ejecutado directamente en Zsh, `f` hace cd automático a la carpeta donde salgas.")
        .kind("cmd")
        .run("$HOME/Scripts/kitty_win.sh --title Finder -o remember_window_size=no -o initial_window_width=136c -o initial_window_height=38c $HOME/Scripts/bin/sequoia-finder .")
        .copy("f")
        .bg(),
        Item::new("Archivos", "Finder: v", "Sequoia Finder: alternar vista", "Cambia entre la vista en tarjetas/cuadrícula aesthetic y 3 columnas tipo Finder.")
            .note("Dentro de Sequoia Finder (Alt+E o f)."),
        Item::new("Archivos", "Finder: h/j/k/l · 1-9", "Sequoia Finder: navegar y favoritos", "Mueve la selección en tarjetas o columnas; 1–9 salta a Favoritos y Recientes (zoxide).")
            .note("Backspace o - sube a la carpeta padre; también admite clic y rueda del mouse."),
        Item::new("Archivos", "Finder: Enter / e", "Sequoia Finder: abrir en Neovim o Skim", "Enter abre carpetas, código/.tex en Neovim o PDFs en Skim; e abre siempre en Neovim.")
            .note("Dentro de Sequoia Finder (Alt+E o f)."),
        Item::new("Archivos", "Finder: P", "Sequoia Finder: Git Commit & Push", "Sube cambios (add -A, commit y push) directo desde la carpeta Git seleccionada o el repo actual.")
            .note("Pide mensaje de commit si hay cambios pendientes, o hace push directo si solo hay commits locales."),
        Item::new("Archivos", "Finder: u / g", "Sequoia Finder: Git Pull / LazyGit", "u hace git pull --ff-only; g abre LazyGit directamente en el repositorio seleccionado.")
            .note("Dentro de Sequoia Finder (Alt+E o f)."),
        Item::new("Archivos", "Finder: l / L", "Sequoia Finder: compilar LaTeX / Live Watch", "l compila el archivo .tex al momento y actualiza el PDF; L activa auto-compilación al guardar.")
            .note("Usa latexmk (o pdflatex) con /Library/TeX/texbin y muestra errores en el panel derecho."),
        Item::new("Archivos", "Finder: Tab · [ / ]", "Sequoia Finder: PDF y vista .tex", "Tab alterna la vista previa de un .tex entre PDF y código fuente; [ y ] cambian páginas del PDF.")
            .note("Renderizado en HD con el protocolo gráfico de Kitty."),
        Item::new("Archivos", "Finder: Espacio / O", "Sequoia Finder: Quick Look / Finder clásico", "Espacio abre Quick Look nativo de macOS; O revela el elemento en el Finder clásico.")
            .note("o abre el archivo con Skim (PDF) o la app predeterminada de macOS."),
        Item::new("Archivos", "Finder: / · f · z", "Sequoia Finder: filtrar y buscar", "/ filtra en vivo, f busca recursivamente (fd + fzf) y z salta con zoxide + fzf.")
            .note("Esc limpia el filtro activo dentro de Sequoia Finder."),
        Item::new("Archivos", "Finder: n / r / d", "Sequoia Finder: crear, renombrar, Papelera", "n crea archivo (o carpeta terminando en /), r renombra y d envía a la Papelera de macOS.")
            .note("Usa /usr/bin/trash para borrar de forma segura."),
        Item::new("Archivos", "Finder: y/x/c · m", "Sequoia Finder: copiar, cortar, pegar", "y copia, x corta, c pega y m marca o desmarca elementos para selección múltiple.")
            .note("Dentro de Sequoia Finder (Alt+E o f)."),
        Item::new("Archivos", "Finder: b / p / . / s", "Sequoia Finder: paneles, ocultos y orden", "b oculta/muestra barra lateral, p el preview, . archivos ocultos y s cambia el orden.")
            .note("Ordena por nombre, fecha, tamaño o tipo (siempre carpetas primero)."),
        Item::new("Archivos", "Finder: Y / t / ?", "Sequoia Finder: ruta, shell y ayuda", "Y copia la ruta absoluta, t abre una shell en esa carpeta y ? muestra todos los atajos.")
            .note("q sale (y si abriste con `f`, te deja en la última carpeta visitada)."),
        Item::new("Archivos", "Finder: a / Clic der.", "Sequoia Finder: menú de acciones", "Abre el menú contextual estilo Finder con todas las herramientas nativas de macOS.")
            .note("Muévete con j/k y Enter, o presiona directamente la tecla mostrada."),
        Item::new("Archivos", "Finder: A / S", "Sequoia Finder: AirDrop y Compartir", "A envía los archivos seleccionados por AirDrop; S abre la hoja nativa Compartir de macOS.")
            .note("Funciona con un archivo o selección múltiple (m) vía bridge nativo AppKit."),
        Item::new("Archivos", "Finder: w / i", "Sequoia Finder: Abrir con / Información", "w lista las apps de macOS compatibles para abrir el archivo; i muestra Obtener información.")
            .note("En carpetas, i calcula el tamaño total en segundo plano (du -sh)."),
        Item::new("Archivos", "Finder: T", "Sequoia Finder: etiquetas de color", "Aplica o quita las 7 etiquetas nativas de color de macOS Finder (1–7 o Espacio; 0 limpia).")
            .note("Se guardan en com.apple.metadata:_kMDItemUserTags y se sincronizan con Finder."),
        Item::new("Archivos", "Finder: D / Z / K", "Sequoia Finder: duplicar, zip y alias", "D duplica, Z comprime en .zip (o descomprime si es .zip/.tar) y K crea un alias (symlink).")
            .note("Usa ditto/tar nativos de macOS para conservar recursos."),
        Item::new("Archivos", "Finder: C", "Sequoia Finder: copiar archivo (Cmd+V)", "Coloca el archivo real en el portapapeles de macOS para pegarlo con Cmd+V en cualquier app.")
            .note("Útil para pegar PDFs o imágenes en correo, navegador, Slack o Finder."),
        Item::new("Archivos", "mkdir -p <ruta>", "Crear carpeta (y subcarpetas)", "Crea la carpeta indicada dentro del directorio actual (crea rutas anidadas).")
            .note("Ejemplo: proyectos/2026/notas")
            .kind("prompt").prompt("Nueva carpeta (ruta): ").run("__MKDIR__").copy("mkdir -p ").bg(),
        Item::new("Archivos", "touch <archivo>", "Crear archivo vacío", "Crea un archivo nuevo en el directorio actual (crea carpetas padre si faltan).")
            .note("Ejemplo: notas/idea.md")
            .kind("prompt").prompt("Nuevo archivo (ruta): ").run("__TOUCH__").copy("touch ").bg(),
        Item::new("Archivos", "Cmd + Shift + N", "Nueva carpeta en Finder", "Crea una carpeta nueva en la ventana activa de Finder."),
        Item::new("Archivos", "ls", "Listar archivos (eza)", "Lista la carpeta actual con iconos y colores (alias de eza en .zshrc).")
            .kind("cmd").run("eza --color=always --icons=always").pause(),
        Item::new("Archivos", "ls -la", "Listar todo con ocultos", "Muestra permisos, tamaños y archivos ocultos usando eza.")
            .kind("cmd").run("eza -la --color=always --icons=always").pause(),
        Item::new("Archivos", "cat <archivo>", "Ver archivo con sintaxis (bat)", "Muestra contenido con números de línea y colores (alias de bat en .zshrc).")
            .copy("bat "),
        Item::new("Archivos", "open .", "Abrir carpeta actual en Finder", "Abre el directorio donde se ejecutó `comandos` en Finder.")
            .kind("cmd").run("open .").bg(),
        Item::new("Archivos", "fd <texto>", "Buscar archivos rápido (fd)", "Encuentra archivos o carpetas por nombre ignorando .gitignore.")
            .kind("prompt").prompt("Buscar archivo (fd): ").run("fd --color=always {arg}").copy("fd ").pause(),
        Item::new("Archivos", "rg \"<texto>\"", "Buscar texto en archivos (rg)", "Busca coincidencias dentro del contenido de los archivos con ripgrep.")
            .kind("prompt").prompt("Buscar texto (rg): ").run("rg --color=always -n {arg}").copy("rg ").pause(),
        Item::new("Archivos", "cp -r <orig> <dest>", "Copiar carpeta recursivo", "Copia un directorio completo y todo su contenido al destino.").copy("cp -r "),
        Item::new("Archivos", "mv <orig> <dest>", "Mover o renombrar", "Mueve un archivo/carpeta a otra ruta o cambia su nombre.").copy("mv "),
        Item::new("Archivos", "rm -ri <ruta>", "Borrar pidiendo confirmación", "Elimina archivos o carpetas preguntando antes de borrar cada elemento.").copy("rm -ri "),
        Item::new("Archivos", "Cmd + Shift + .", "Mostrar ocultos en Finder", "Alterna la visibilidad de archivos y carpetas que empiezan por punto."),
        Item::new("Archivos", "Cmd + Opt + C", "Copiar ruta en Finder", "Copia la ruta absoluta del archivo o carpeta seleccionada."),
        Item::new("Archivos", "Cmd + Opt + V", "Mover (cortar y pegar)", "Después de copiar con Cmd+C en Finder, mueve el archivo en lugar de duplicarlo."),
        // ── Mi Mac (Scripts Sequoia) ─────────────────────────────────────
        Item::new("Mi Mac", "Alt + W / walnext", "Rotar wallpaper y Pywal16", "Cambia el fondo y actualiza Kitty, JankyBorders, Neovim, btop y Übersicht.")
            .note("Usa `walnext --dynamic` para extraer paleta clara del fondo.")
            .kind("cmd").run("$HOME/Scripts/set_wallpaper.sh").bg(),
        Item::new("Mi Mac", "Alt + D / readmode", "Modo Lectura (B/N)", "Activa o desactiva el filtro de escala de grises nativo de macOS.")
            .kind("cmd").run("$HOME/Scripts/toggle_reading_mode.sh toggle").bg(),
        Item::new("Mi Mac", "pomo toggle", "Pomodoro: iniciar / pausar", "Alterna el temporizador Pomodoro (ciclos 25 / 5 / 15 min).")
            .kind("cmd").run("$HOME/Scripts/bin/sequoia-pomo toggle").bg(),
        Item::new("Mi Mac", "pomo status", "Pomodoro: ver estado", "Muestra el estado y tiempo restante del Pomodoro actual.")
            .kind("cmd").run("$HOME/Scripts/bin/sequoia-pomo status").bg(),
        Item::new("Mi Mac", "Alt + B", "Modo Lock redes en Chrome", "Activa o desactiva el bloqueo de distracciones en Chrome.")
            .kind("cmd").run("$HOME/Scripts/widgets/actions.sh lock-toggle").bg(),
        Item::new("Mi Mac", "Alt + Y", "Buscar audio de YouTube", "Busca y elige audio de YouTube (top 3, sin video ni anuncios).")
            .kind("cmd").run("$HOME/Scripts/widgets/actions.sh yt-search-pick").bg(),
        Item::new("Mi Mac", "Alt + Shift + Y", "Pausar / reanudar YouTube", "Alterna reproducción/pausa del daemon local de audio de YouTube.")
            .kind("cmd").run("$HOME/Scripts/widgets/actions.sh yt-toggle").bg(),
        Item::new("Mi Mac", "Alt + M", "Recorte OCR (kandly-snip)", "Captura una región de pantalla para reconocer ecuación offline.")
            .kind("cmd").run("$HOME/.local/bin/kandly-snip").bg(),
        Item::new("Mi Mac", "Alt + Shift + M", "Dictado rápido (kandly)", "Activa el dictado por voz de Kandly.")
            .kind("cmd").run("$HOME/.local/bin/kandly-dictate").bg(),
        Item::new("Mi Mac", "desktop-hide", "Ocultar iconos escritorio", "Oculta los iconos del escritorio en Finder para despejar el fondo.")
            .kind("cmd").run("defaults write com.apple.finder CreateDesktop -bool false && killall Finder").bg(),
        Item::new("Mi Mac", "desktop-show", "Mostrar iconos escritorio", "Vuelve a mostrar los iconos del escritorio en Finder.")
            .kind("cmd").run("defaults write com.apple.finder CreateDesktop -bool true && killall Finder").bg(),
        Item::new("Mi Mac", "btop", "Monitor de sistema (btop)", "Abre btop (CPU, RAM, disco, red) con el tema Pywal actual.")
            .kind("cmd").run("btop"),
        Item::new("Mi Mac", "fastfetch", "Resumen del sistema", "Muestra información de hardware, macOS y tema en terminal.")
            .kind("cmd").run("fastfetch").pause(),
        Item::new("Mi Mac", "piano", "Abrir Piano Studio", "Lanza `piano-studio` mediante `uv run`.")
            .kind("cmd").run("uv run --project \"$HOME/Documents/piano-studio\" piano-studio"),
        // ── IA & Git ─────────────────────────────────────────────────────
        Item::new("IA & Git", "Alt + G / agy", "Antigravity CLI interactivo", "Inicia una sesión interactiva de IA en terminal (alias `ag` y `ai`).")
            .kind("cmd").run("agy"),
        Item::new("IA & Git", "ask \"<pregunta>\"", "Consulta rápida a IA", "Envía una pregunta puntual a `agy -p` sin abrir sesión completa.")
            .kind("prompt").prompt("Pregunta para agy: ").run("agy -p {arg}").copy("ask \"\"").pause(),
        Item::new("IA & Git", "gdiff", "Revisar git diff con IA", "Analiza el `git diff` actual (o staged) en español usando `agy`.")
            .kind("cmd")
            .run("diff_out=$(git diff); [ -z \"$diff_out\" ] && diff_out=$(git diff --staged); if [ -z \"$diff_out\" ]; then echo \"No hay cambios en git diff ni en staged.\"; else printf \"%s\\n\" \"$diff_out\" | agy -p \"Revisa este git diff de forma concisa en español: posibles bugs, mejoras y resumen breve.\"; fi")
            .copy("gdiff").pause(),
        Item::new("IA & Git", "lg", "Abrir LazyGit", "Interfaz visual en terminal para staging, commits, ramas y diffs.")
            .kind("cmd").run("lazygit"),
        Item::new("IA & Git", "git status -s", "Estado corto de Git", "Muestra archivos modificados y sin seguimiento de forma compacta.")
            .kind("cmd").run("git status -s").pause(),
        Item::new("IA & Git", "git diff", "Ver cambios (git diff)", "Muestra las líneas modificadas pendientes de commit.")
            .kind("cmd").run("git diff").pause(),
        Item::new("IA & Git", "git log --oneline -n 15", "Historial compacto", "Muestra los últimos 15 commits en una línea cada uno.")
            .kind("cmd").run("git log --oneline -n 15").pause(),
        Item::new("IA & Git", "git log --oneline --graph --all -n 20", "Árbol visual de commits", "Grafica las ramas y commits recientes de todo el repositorio.")
            .kind("cmd").run("git log --oneline --graph --all -n 20").pause(),
        Item::new("IA & Git", "git branch -a", "Listar ramas (local/remoto)", "Muestra todas las ramas locales y remotas disponibles.")
            .kind("cmd").run("git branch -a").pause(),
        Item::new("IA & Git", "git switch <rama>", "Cambiar de rama", "Cambia el directorio de trabajo a una rama existente.").copy("git switch "),
        Item::new("IA & Git", "git switch -c <nueva-rama>", "Crear rama y cambiar", "Crea una nueva rama desde HEAD y cambia inmediatamente a ella.").copy("git switch -c "),
        Item::new("IA & Git", "git merge <rama>", "Fusionar rama", "Integra los commits de `<rama>` dentro de tu rama actual.").copy("git merge "),
        Item::new("IA & Git", "git pull --rebase", "Traer cambios con rebase", "Descarga cambios remotos y reaplica tus commits locales encima.")
            .kind("cmd").run("git pull --rebase").pause(),
        Item::new("IA & Git", "git push -u origin <rama>", "Subir rama (upstream)", "Publica la rama en origin y la deja rastreada para futuros push/pull.").copy("git push -u origin "),
        Item::new("IA & Git", "git stash", "Guardar cambios temporal", "Apila cambios sin commitear para dejar el árbol limpio.")
            .note("Usa `git stash pop` para recuperarlos después.")
            .kind("cmd").run("git stash").pause(),
        Item::new("IA & Git", "git stash pop", "Recuperar último stash", "Aplica y elimina de la pila el último stash guardado.")
            .kind("cmd").run("git stash pop").pause(),
        Item::new("IA & Git", "git stash list", "Ver lista de stashes", "Muestra todos los snapshots temporales guardados en stash.")
            .kind("cmd").run("git stash list").pause(),
        Item::new("IA & Git", "git restore <archivo>", "Descartar cambios locales", "Restaura un archivo al último commit, descartando cambios sin stage.").copy("git restore "),
        Item::new("IA & Git", "git restore --staged <archivo>", "Sacar de staging", "Quita un archivo del área de stage sin borrar tus ediciones.").copy("git restore --staged "),
        Item::new("IA & Git", "git reset --soft HEAD~1", "Deshacer último commit", "Revierte el último commit manteniendo los cambios en staging."),
        Item::new("IA & Git", "git commit --amend --no-edit", "Añadir al último commit", "Incluye los cambios staged en el último commit sin cambiar su mensaje."),
        Item::new("IA & Git", "git cherry-pick <hash>", "Copiar commit específico", "Aplica en tu rama actual un commit puntual de otra rama.").copy("git cherry-pick "),
        Item::new("IA & Git", "git remote -v", "Ver remotos configurados", "Muestra las URLs de fetch y push de los repositorios remotos.")
            .kind("cmd").run("git remote -v").pause(),
        Item::new("IA & Git", "git clone <url>", "Clonar repositorio", "Descarga una copia completa de un repositorio remoto.").copy("git clone "),
        Item::new("IA & Git", "gh pr status", "Estado de Pull Requests", "Consulta PRs abiertos, asignados o creados con GitHub CLI (`gh`).")
            .kind("cmd").run("gh pr status").pause(),
        Item::new("IA & Git", "git add -A && git commit -m \"msg\"", "Guardar todo en un commit", "Prepara todos los cambios del repo y crea un commit nuevo."),
        Item::new("IA & Git", "stow -v -t ~ <paquete>", "Enlazar dotfiles (GNU Stow)", "Crea symlinks desde ~/Documents/Linux hacia ~ para un paquete.")
            .note("Ejemplo dentro del repo: stow -v -t ~ aerospace scripts zsh").copy("stow -v -t ~ "),
        // ── Notas & Nvim ─────────────────────────────────────────────────
        Item::new("Notas & Nvim", "<leader>t  (.typ)", "Abrir PDF compilado (Typst)", "Abre el PDF compilado automáticamente por tinymist en Sioyek o Skim."),
        Item::new("Notas & Nvim", "<leader>kp  (.md)", "Abrir PDF hermano en Skim", "Busca el PDF con el mismo nombre (o frontmatter) y lo abre en Skim."),
        Item::new("Notas & Nvim", "<leader>ch  (.md)", "Marcar checkbox (Obsidian)", "Alterna entre [ ] y [x] en la tarea actual."),
        Item::new("Notas & Nvim", "<leader>kl", "Apple Pencil → LaTeX", "Captura un trazo desde iPad e inserta la ecuación LaTeX (`:KandlyLatex`).").copy(":KandlyLatex"),
        Item::new("Notas & Nvim", "<leader>kt", "Apple Pencil → TikZ", "Captura un diagrama desde iPad e inserta código TikZ (`:KandlyTikz`).").copy(":KandlyTikz"),
        Item::new("Notas & Nvim", "<leader>ks", "Apple Pencil → SVG", "Captura un trazo desde iPad e inserta SVG (`:KandlySvg`).").copy(":KandlySvg"),
        Item::new("Notas & Nvim", ":WalReload", "Recargar paleta en Neovim", "Vuelve a aplicar los colores de Pywal16 dentro de Neovim."),
        Item::new("Notas & Nvim", "nvim ~/Notes", "Abrir bóveda personal", "Abre tu bóveda de Obsidian ~/Notes directamente en Neovim.")
            .kind("cmd").run("nvim \"$HOME/Notes\""),
        // ── macOS ────────────────────────────────────────────────────────
        Item::new("macOS", "Cmd + Space", "Abrir Raycast / Spotlight", "Lanzador rápido para apps, portapapeles, cálculos y comandos.")
            .note("Raycast está ejecutándose en tu Mac."),
        Item::new("macOS", "Cmd + Shift + 4", "Captura de selección", "Guarda un recorte de pantalla; añade Ctrl para copiar al portapapeles."),
        Item::new("macOS", "Cmd + Shift + 5", "Panel captura / video", "Abre los controles de captura de pantalla y grabación de video."),
        Item::new("macOS", "Cmd + Ctrl + Q", "Bloquear pantalla", "Bloquea la sesión de macOS inmediatamente."),
        Item::new("macOS", "Cmd + Tab / Cmd + `", "Cambiar app / ventana", "Cmd+Tab cambia entre apps; Cmd+` alterna ventanas de la misma app."),
        Item::new("macOS", "Cmd + H / Cmd + M", "Ocultar / minimizar", "Oculta toda la aplicación (Cmd+H) o minimiza la ventana actual (Cmd+M)."),
        Item::new("macOS", "Ctrl + Cmd + Space", "Emojis y símbolos", "Abre el selector de emojis, flechas y símbolos matemáticos."),
        Item::new("macOS", "Option (der) + Q / 2", "Escribir @ en teclado LatAm", "Usa Option DERECHO para símbolos especiales (@, \\, [, ], {, }).")
            .note("En Kitty, Option IZQUIERDO está reservado como tecla Alt para atajos."),
        Item::new("macOS", "pbcopy / pbpaste", "Portapapeles en terminal", "Ejemplo: `pwd | pbcopy` copia la ruta actual; `pbpaste` la imprime.").copy("pwd | pbcopy"),
        // ── Python & C ───────────────────────────────────────────────────
        Item::new("Python & C", "Py: list / dict / set / tuple", "Estructuras básicas", "xs = [1, 2]; d = {\"k\": 1}; s = {1, 2}; t = (1, 2)")
            .note("Lista mutable, tupla inmutable, set sin duplicados, dict búsqueda O(1).")
            .copy("xs = [1, 2]\nd = {\"k\": 1}\ns = {1, 2}\nt = (1, 2)")
            .example("xs = [1, 2]\nxs.append(3)\nd = {\"a\": 1, \"b\": 2}\ns = {1, 2, 2, 3}\nt = (10, 20)\nprint(xs, d[\"b\"], s, t[0])", "[1, 2, 3] 2 {1, 2, 3} 10"),
        Item::new("Python & C", "Py: comprensión lista/dict", "List / dict comprehension", "[x*2 for x in xs if x > 0]  |  {k: v for k, v in items}")
            .copy("[x for x in items if cond]")
            .example("nums = [-1, 2, 3, 4]\ndobles = [x * 2 for x in nums if x > 0]\ncuad = {x: x ** 2 for x in (2, 3)}\nprint(dobles)\nprint(cuad)", "[4, 6, 8]\n{2: 4, 3: 9}"),
        Item::new("Python & C", "Py: for + enumerate / zip", "Iteración con índice / pares", "for i, val in enumerate(xs):  |  for a, b in zip(xs, ys):")
            .copy("for i, val in enumerate(xs):\n    ")
            .example("frutas = [\"uva\", \"pera\"]\nprecios = [30, 25]\nfor i, (f, p) in enumerate(zip(frutas, precios), 1):\n    print(f\"{i}. {f}: ${p}\")", "1. uva: $30\n2. pera: $25"),
        Item::new("Python & C", "Py: slicing xs[ini:fin:paso]", "Rebanado de secuencias", "xs[:3] (primeros 3), xs[-1] (último), xs[::-1] (invertir).")
            .copy("xs[start:stop:step]")
            .example("xs = [10, 20, 30, 40, 50]\nprint(xs[:3])\nprint(xs[-2:])\nprint(xs[::-1])", "[10, 20, 30]\n[40, 50]\n[50, 40, 30, 20, 10]"),
        Item::new("Python & C", "Py: def / lambda / tipado", "Funciones y type hints", "def suma(a: int, b: int = 0) -> int: return a + b  |  f = lambda x: x * 2")
            .copy("def func(a: int, b: int = 0) -> int:\n    return a + b")
            .example("def suma(a: int, b: int = 10) -> int:\n    return a + b\n\ndoble = lambda x: x * 2\nprint(suma(5), suma(5, 3), doble(7))", "15 8 14"),
        Item::new("Python & C", "Py: class / @dataclass", "Clases y dataclasses", "@dataclass class Punto: x: float; y: float")
            .note("Genera automáticamente __init__, __repr__ y ==.")
            .copy("from dataclasses import dataclass\n\n@dataclass\nclass Punto:\n    x: float\n    y: float")
            .example("from dataclasses import dataclass\n\n@dataclass\nclass Punto:\n    x: float\n    y: float\n\np = Punto(3.0, 4.0)\nprint(p, p == Punto(3.0, 4.0))", "Punto(x=3.0, y=4.0) True"),
        Item::new("Python & C", "Py: with open(...)", "Lectura / escritura de archivo", "with open(\"archivo.txt\", \"r\", encoding=\"utf-8\") as f: texto = f.read()")
            .copy("with open(\"archivo.txt\", \"r\", encoding=\"utf-8\") as f:\n    texto = f.read()")
            .example("with open(\"nota.txt\", \"w\", encoding=\"utf-8\") as f:\n    f.write(\"Hola macOS\")\n\nwith open(\"nota.txt\", \"r\", encoding=\"utf-8\") as f:\n    print(f.read())", "Hola macOS"),
        Item::new("Python & C", "Py: try / except / finally", "Manejo de excepciones", "try: ... except ValueError as e: ... finally: ...")
            .copy("try:\n    pass\nexcept ValueError as e:\n    print(e)\nfinally:\n    pass")
            .example("try:\n    n = int(\"abc\")\nexcept ValueError as e:\n    print(\"Error:\", e)\nfinally:\n    print(\"Limpieza lista\")", "Error: invalid literal for int() with base 10: 'abc'\nLimpieza lista"),
        Item::new("Python & C", "Py: f-strings", "Formato de cadenas", "f\"{val:.2f}\" (2 dec.), f\"{n:,}\" (miles), f\"{x=}\" (debug rápido).")
            .copy("f\"{val:.2f}\"")
            .example("pi, n, x = 3.14159, 12500, 42\nprint(f\"pi={pi:.2f} | n={n:,} | {x=}\")", "pi=3.14 | n=12,500 | x=42"),
        Item::new("Python & C", "Py: venv / uv", "Entorno virtual y ejecución", "python3 -m venv .venv && source .venv/bin/activate  (o `uv run script.py`).")
            .copy("python3 -m venv .venv && source .venv/bin/activate")
            .example("python3 -m venv .venv\nsource .venv/bin/activate\npython3 --version\n# Alternativa directa:\nuv run script.py", "(.venv) $ python3 --version\nPython 3.15.3"),
        Item::new("Python & C", "C: plantilla main", "Estructura base de programa C", "#include <stdio.h>  +  int main(int argc, char **argv) { return 0; }")
            .copy("#include <stdio.h>\n\nint main(void) {\n    return 0;\n}\n")
            .example("#include <stdio.h>\n\nint main(int argc, char **argv) {\n    printf(\"Args: %d (%s)\\n\", argc, argv[0]);\n    return 0;\n}", "Args: 1 (./main)"),
        Item::new("Python & C", "C: punteros * y &", "Direcciones y desreferencia", "int x = 10; int *p = &x; *p = 20;")
            .note("& obtiene la dirección de memoria; * accede al valor apuntado.")
            .copy("int x = 10;\nint *p = &x;\n*p = 20;")
            .example("int x = 10;\nint *p = &x;\n*p = 25;\nprintf(\"x=%d *p=%d\\n\", x, *p);", "x=25 *p=25"),
        Item::new("Python & C", "C: struct + typedef", "Estructuras de datos", "typedef struct { double x, y; } Punto; Punto p = {1.0, 2.0};")
            .note("Usa p.x en valor y p->x cuando manejas un puntero a struct.")
            .copy("typedef struct {\n    double x, y;\n} Punto;\n")
            .example("typedef struct {\n    double x, y;\n} Punto;\n\nPunto p = {3.0, 4.0};\nPunto *ptr = &p;\nprintf(\"(%.1f, %.1f)\\n\", p.x, ptr->y);", "(3.0, 4.0)"),
        Item::new("Python & C", "C: memoria dinámica", "malloc / calloc / free", "int *a = malloc(n * sizeof *a); if (!a) return 1; ... free(a);")
            .note("Incluye <stdlib.h>. También disponibles calloc y realloc.")
            .copy("int *a = malloc(n * sizeof *a);\nif (!a) return 1;\nfree(a);")
            .example("#include <stdlib.h>\nint *a = malloc(3 * sizeof *a);\nif (!a) return 1;\nfor (int i = 0; i < 3; i++) a[i] = i + 7;\nprintf(\"%d %d %d\\n\", a[0], a[1], a[2]);\nfree(a);", "7 8 9"),
        Item::new("Python & C", "C: for / while / switch", "Control de flujo", "for (size_t i = 0; i < n; i++) {}  |  switch (c) { case 1: break; default: break; }")
            .copy("for (size_t i = 0; i < n; i++) {\n    \n}")
            .example("for (size_t i = 0; i < 3; i++) {\n    switch (i) {\n        case 0: printf(\"cero \"); break;\n        default: printf(\"%zu \", i); break;\n    }\n}", "cero 1 2"),
        Item::new("Python & C", "C: arrays y strings", "Cadenas terminadas en '\\0'", "char s[32] = \"hola\"; usa strlen, snprintf y strcmp (<string.h>).")
            .copy("char s[32] = \"hola\";")
            .example("#include <string.h>\nchar s[32] = \"hola\";\nprintf(\"len=%zu cmp=%d\\n\",\n       strlen(s), strcmp(s, \"hola\"));", "len=4 cmp=0"),
        Item::new("Python & C", "C: printf / scanf formatos", "Especificadores de formato", "%d (int), %ld (long), %zu (size_t), %.2f (double), %s (str), %p (puntero).")
            .copy("printf(\"%d\\n\", x);")
            .example("int d = 42;\ndouble f = 3.1415;\nsize_t z = sizeof(d);\nprintf(\"d=%d f=%.2f zu=%zu s=%s\\n\",\n       d, f, z, \"ok\");", "d=42 f=3.14 zu=4 s=ok"),
        Item::new("Python & C", "C: archivos FILE*", "Abrir y cerrar archivos", "FILE *f = fopen(\"a.txt\", \"r\"); if (f) { ... fclose(f); }")
            .copy("FILE *f = fopen(\"a.txt\", \"r\");\nif (f) {\n    fclose(f);\n}")
            .example("FILE *f = fopen(\"dato.txt\", \"w\");\nif (f) {\n    fprintf(f, \"Valor: %d\\n\", 99);\n    fclose(f);\n}", "(crea dato.txt con:)\nValor: 99"),
        Item::new("Python & C", "C: compilar (clang/gcc)", "Compilar con warnings y C17", "clang -Wall -Wextra -O2 -std=c17 main.c -o main && ./main")
            .note("En macOS `gcc` es un alias de Apple Clang.")
            .copy("clang -Wall -Wextra -O2 -std=c17 main.c -o main && ./main")
            .example("clang -Wall -Wextra -O2 -std=c17 \\\n  main.c -o main\n./main", "(sin warnings)\nHola desde C17!"),
    ];
    items.extend(load_custom_items());
    items
}
