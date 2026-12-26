#!/usr/bin/env python3
"""Comandos & Atajos — TUI ligera para macOS (Sequoia / AeroSpace / Kitty / Zsh)."""
from __future__ import annotations

import curses
import json
import locale
import os
import shlex
import subprocess
import sys
import unicodedata
from dataclasses import dataclass
from pathlib import Path
from typing import List, Optional, Tuple


def _setup_env() -> None:
    """Enrich PATH and configure UTF-8 locale + fast ESC handling."""
    home = str(Path.home())
    extra_paths = [
        "/opt/homebrew/bin",
        "/opt/homebrew/sbin",
        os.path.join(home, ".local", "bin"),
        os.path.join(home, "Scripts"),
        "/usr/local/bin",
    ]
    current = os.environ.get("PATH", "").split(":") if os.environ.get("PATH") else []
    merged: List[str] = []
    for p in extra_paths + current:
        if p and p not in merged:
            merged.append(p)
    os.environ["PATH"] = ":".join(merged)

    if not os.environ.get("LANG") and not os.environ.get("LC_ALL"):
        os.environ["LANG"] = "es_MX.UTF-8"

    for loc in ("", "es_MX.UTF-8", "en_US.UTF-8", "C.UTF-8"):
        try:
            locale.setlocale(locale.LC_ALL, loc)
            break
        except locale.Error:
            continue

    os.environ.setdefault("ESCDELAY", "25")


BASE_CATEGORIES: List[str] = [
    "Ventanas",
    "Terminal",
    "Archivos",
    "Mi Mac",
    "IA & Git",
    "Notas & Nvim",
    "macOS",
    "Python & C",
]
CUSTOM_CATEGORY = "Personal"
ALL_CATEGORY = "Todos"


def _short_cat(cat: str) -> str:
    return cat.replace("Notas & Nvim", "Notas").replace("Python & C", "Py & C")


@dataclass
class Item:
    category: str
    keys: str
    title: str
    desc: str
    note: str = ""
    kind: str = "shortcut"  # "shortcut" | "cmd" | "prompt"
    run_cmd: str = ""
    copy_text: str = ""
    background: bool = False
    pause: bool = False
    prompt_label: str = ""
    custom: bool = False
    example: str = ""
    output: str = ""

    def text_to_copy(self) -> str:
        if self.example and self.kind != "cmd":
            return self.example
        if self.copy_text:
            return self.copy_text
        if self.run_cmd and "{arg}" not in self.run_cmd:
            return self.run_cmd
        return self.keys

    def action_hint(self) -> str:
        if self.kind == "cmd":
            return "Enter: ejecutar · c: copiar"
        if self.kind == "prompt":
            return "Enter: pedir dato y ejecutar · c: copiar"
        if self.example:
            return "Enter / c: copiar ejemplo"
        return "Enter / c: copiar atajo"


def _normalize(text: str) -> str:
    """Lowercase and strip accents for forgiving Spanish search."""
    decomposed = unicodedata.normalize("NFD", text.lower())
    return "".join(ch for ch in decomposed if unicodedata.category(ch) != "Mn")


def _custom_file_path() -> Path:
    override = os.environ.get("COMANDOS_CUSTOM_FILE")
    if override:
        return Path(override).expanduser()
    return Path.home() / ".config" / "comandos" / "custom.json"


def _load_custom_items() -> List[Item]:
    path = _custom_file_path()
    if not path.is_file():
        return []
    try:
        raw = json.loads(path.read_text(encoding="utf-8"))
    except (OSError, json.JSONDecodeError):
        return []
    if not isinstance(raw, list):
        return []
    items: List[Item] = []
    for entry in raw:
        if not isinstance(entry, dict):
            continue
        keys = str(entry.get("keys", "")).strip()
        title = str(entry.get("title", "")).strip()
        if not keys or not title:
            continue
        cmd = str(entry.get("cmd", "")).strip()
        kind = str(entry.get("kind", "cmd" if cmd else "shortcut")).strip()
        if kind not in ("shortcut", "cmd", "prompt"):
            kind = "cmd" if cmd else "shortcut"
        category = str(entry.get("category", CUSTOM_CATEGORY)).strip() or CUSTOM_CATEGORY
        items.append(
            Item(
                category=category,
                keys=keys,
                title=title,
                desc=str(entry.get("desc", title)).strip() or title,
                note=str(entry.get("note", "Comando personalizado")).strip(),
                kind=kind,
                run_cmd=cmd,
                copy_text=cmd or keys,
                background=False,
                pause=bool(cmd),
                custom=True,
            )
        )
    return items


def _save_custom_items(all_items: List[Item]) -> Tuple[bool, str]:
    path = _custom_file_path()
    custom_data = [
        {
            "category": it.category,
            "keys": it.keys,
            "title": it.title,
            "desc": it.desc,
            "note": it.note,
            "cmd": it.run_cmd,
            "kind": it.kind,
        }
        for it in all_items
        if it.custom
    ]
    try:
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(
            json.dumps(custom_data, ensure_ascii=False, indent=2) + "\n",
            encoding="utf-8",
        )
        return True, f"Guardado en {path}"
    except OSError as exc:
        return False, f"Error al guardar: {exc}"


def _build_catalog() -> List[Item]:
    items: List[Item] = [
        # ── Ventanas (AeroSpace) ─────────────────────────────────────────
        Item(
            category="Ventanas",
            keys="Alt + /",
            title="Dividir / rotar pantalla",
            desc="Alterna la orientación de las ventanas (tiles horizontal ↔ vertical).",
            note="En teclado Latin American, AeroSpace alt-slash suele ser Option + tecla - (junto a .).",
            kind="shortcut",
        ),
        Item(
            category="Ventanas",
            keys="Alt + ,",
            title="Modo acordeón (apilar)",
            desc="Alterna el layout acordeón horizontal ↔ vertical para apilar ventanas.",
            kind="shortcut",
        ),
        Item(
            category="Ventanas",
            keys="Alt + Space",
            title="Flotante / tiling",
            desc="Alterna la ventana activa entre modo flotante y mosaico automático.",
            kind="shortcut",
        ),
        Item(
            category="Ventanas",
            keys="Alt + F",
            title="Pantalla completa",
            desc="Expande o restaura la ventana activa en fullscreen de AeroSpace.",
            kind="shortcut",
        ),
        Item(
            category="Ventanas",
            keys="Alt + H / J / K / L",
            title="Mover foco entre ventanas",
            desc="Cambia el foco a izquierda (H), abajo (J), arriba (K) o derecha (L).",
            note="Estilo Vim. AeroSpace está activo en tu sesión actual.",
            kind="shortcut",
        ),
        Item(
            category="Ventanas",
            keys="Alt + Shift + H/J/K/L",
            title="Mover ventana activa",
            desc="Reubica la ventana actual en la cuadrícula hacia la dirección indicada.",
            kind="shortcut",
        ),
        Item(
            category="Ventanas",
            keys="Alt + 1..9 / 0",
            title="Cambiar de workspace",
            desc="Salta al espacio de trabajo 1..9 (el 0 corresponde al workspace 10).",
            kind="shortcut",
        ),
        Item(
            category="Ventanas",
            keys="Alt + Shift + 1..9 / 0",
            title="Enviar ventana a workspace",
            desc="Mueve la ventana activa al workspace 1..10.",
            kind="shortcut",
        ),
        Item(
            category="Ventanas",
            keys="Alt + R → h/j/k/l",
            title="Redimensionar ventana",
            desc="Entra en modo resize (±50 px con h/j/k/l). Pulsa Enter o Esc para salir.",
            kind="shortcut",
        ),
        Item(
            category="Ventanas",
            keys="Alt + Shift + C",
            title="Recargar AeroSpace",
            desc="Ejecuta `aerospace reload-config` tras editar aerospace.toml.",
            kind="cmd",
            run_cmd="aerospace reload-config",
            background=True,
        ),
        Item(
            category="Ventanas",
            keys="Alt + Enter",
            title="Abrir nueva Kitty",
            desc="Lanza una nueva ventana independiente de la terminal Kitty.",
            kind="cmd",
            run_cmd="$HOME/Scripts/kitty_win.sh",
            background=True,
        ),
        Item(
            category="Ventanas",
            keys="Alt + E",
            title="Abrir Sequoia Finder en ~",
            desc="Abre tu Finder TUI personalizado (tarjetas, Git push, Neovim, PDF y LaTeX en vivo).",
            note="En Zsh también puedes usar `f` para hacer cd a la carpeta al salir.",
            kind="cmd",
            run_cmd='$HOME/Scripts/kitty_win.sh --title Finder -o remember_window_size=no -o initial_window_width=136c -o initial_window_height=38c $HOME/Scripts/finder.py ~',
            background=True,
        ),
        Item(
            category="Ventanas",
            keys="Alt + A",
            title="Abrir Comandos (este panel)",
            desc="Abre este programa en una ventana flotante de Kitty desde cualquier app.",
            note="Configurado en ~/.config/aerospace/aerospace.toml.",
            kind="shortcut",
        ),
        # ── Terminal (Kitty + Zsh + fzf + zoxide) ────────────────────────
        Item(
            category="Terminal",
            keys="Cmd + Enter",
            title="Dividir terminal (Kitty)",
            desc="Abre un nuevo split/panel dentro de la pestaña actual de Kitty.",
            kind="shortcut",
        ),
        Item(
            category="Terminal",
            keys="Cmd + W",
            title="Cerrar split o ventana Kitty",
            desc="Cierra el panel dividido actual; si es el último, cierra la ventana.",
            kind="shortcut",
        ),
        Item(
            category="Terminal",
            keys="Cmd + ] / [",
            title="Cambiar entre splits",
            desc="Mueve el foco al panel dividido siguiente (]) o anterior ([) en Kitty.",
            kind="shortcut",
        ),
        Item(
            category="Terminal",
            keys="Cmd + T",
            title="Nueva pestaña en Kitty",
            desc="Crea una nueva pestaña en la misma ventana de terminal.",
            kind="shortcut",
        ),
        Item(
            category="Terminal",
            keys="Cmd + Shift + ] / [",
            title="Cambiar de pestaña Kitty",
            desc="Alterna entre pestañas abiertas hacia adelante o atrás.",
            kind="shortcut",
        ),
        Item(
            category="Terminal",
            keys="Cmd + + / - / 0",
            title="Zoom de fuente en Kitty",
            desc="Aumenta (+), reduce (-) o restablece (0) el tamaño de letra (base: 15pt).",
            kind="shortcut",
        ),
        Item(
            category="Terminal",
            keys="Ctrl + R",
            title="Buscar historial (fzf)",
            desc="Busca comandos anteriores de forma difusa con fzf integrado en Zsh.",
            kind="shortcut",
        ),
        Item(
            category="Terminal",
            keys="Ctrl + T",
            title="Buscar archivo e insertar",
            desc="Abre fzf para elegir un archivo e inserta su ruta en la línea actual.",
            kind="shortcut",
        ),
        Item(
            category="Terminal",
            keys="Alt (izq) + C",
            title="Buscar carpeta y cd (fzf)",
            desc="Busca una subcarpeta con fzf y entra en ella automáticamente.",
            note="Usa Option IZQUIERDO (kitty.conf tiene macos_option_as_alt left).",
            kind="shortcut",
        ),
        Item(
            category="Terminal",
            keys="z <nombre>",
            title="Saltar a carpeta frecuente",
            desc="Navega rápido usando zoxide. Ejemplos: `z linux`, `z notes`, `z scripts`.",
            kind="shortcut",
            copy_text="z ",
        ),
        Item(
            category="Terminal",
            keys="Ctrl + L",
            title="Limpiar pantalla",
            desc="Limpia la salida visible de la terminal sin borrar el historial.",
            kind="shortcut",
        ),
        Item(
            category="Terminal",
            keys="Ctrl + A / E",
            title="Inicio / final de línea",
            desc="Mueve el cursor al principio (Ctrl+A) o final (Ctrl+E) del comando.",
            kind="shortcut",
        ),
        Item(
            category="Terminal",
            keys="Ctrl + U / W",
            title="Borrar línea / palabra",
            desc="Ctrl+U borra hasta el inicio; Ctrl+W borra la palabra anterior.",
            kind="shortcut",
        ),
        # ── Archivos (Zsh + Finder) ──────────────────────────────────────
        Item(
            category="Archivos",
            keys="f / finder",
            title="Abrir Sequoia Finder en la carpeta actual",
            desc="Abre tu Finder TUI personalizado (tarjetas, Git push, Neovim, PDF y LaTeX en vivo).",
            note="Ejecutado directamente en Zsh, `f` hace cd automático a la carpeta donde salgas.",
            kind="cmd",
            run_cmd='$HOME/Scripts/kitty_win.sh --title Finder -o remember_window_size=no -o initial_window_width=136c -o initial_window_height=38c $HOME/Scripts/finder.py .',
            copy_text="f",
            background=True,
        ),
        Item(
            category="Archivos",
            keys="Finder: v",
            title="Sequoia Finder: alternar vista",
            desc="Cambia entre la vista en tarjetas/cuadrícula aesthetic y 3 columnas tipo Finder.",
            note="Dentro de Sequoia Finder (Alt+E o f).",
            kind="shortcut",
        ),
        Item(
            category="Archivos",
            keys="Finder: h/j/k/l · 1-9",
            title="Sequoia Finder: navegar y favoritos",
            desc="Mueve la selección en tarjetas o columnas; 1–9 salta a Favoritos y Recientes (zoxide).",
            note="Backspace o - sube a la carpeta padre; también admite clic y rueda del mouse.",
            kind="shortcut",
        ),
        Item(
            category="Archivos",
            keys="Finder: Enter / e",
            title="Sequoia Finder: abrir en Neovim o Skim",
            desc="Enter abre carpetas, código/.tex en Neovim o PDFs en Skim; e abre siempre en Neovim.",
            note="Dentro de Sequoia Finder (Alt+E o f).",
            kind="shortcut",
        ),
        Item(
            category="Archivos",
            keys="Finder: P",
            title="Sequoia Finder: Git Commit & Push",
            desc="Sube cambios (add -A, commit y push) directo desde la carpeta Git seleccionada o el repo actual.",
            note="Pide mensaje de commit si hay cambios pendientes, o hace push directo si solo hay commits locales.",
            kind="shortcut",
        ),
        Item(
            category="Archivos",
            keys="Finder: u / g",
            title="Sequoia Finder: Git Pull / LazyGit",
            desc="u hace git pull --ff-only; g abre LazyGit directamente en el repositorio seleccionado.",
            note="Dentro de Sequoia Finder (Alt+E o f).",
            kind="shortcut",
        ),
        Item(
            category="Archivos",
            keys="Finder: l / L",
            title="Sequoia Finder: compilar LaTeX / Live Watch",
            desc="l compila el archivo .tex al momento y actualiza el PDF; L activa auto-compilación al guardar.",
            note="Usa latexmk (o pdflatex) con /Library/TeX/texbin y muestra errores en el panel derecho.",
            kind="shortcut",
        ),
        Item(
            category="Archivos",
            keys="Finder: Tab · [ / ]",
            title="Sequoia Finder: PDF y vista .tex",
            desc="Tab alterna la vista previa de un .tex entre PDF y código fuente; [ y ] cambian páginas del PDF.",
            note="Renderizado en HD con el protocolo gráfico de Kitty.",
            kind="shortcut",
        ),
        Item(
            category="Archivos",
            keys="Finder: Espacio / O",
            title="Sequoia Finder: Quick Look / Finder clásico",
            desc="Espacio abre Quick Look nativo de macOS; O revela el elemento en el Finder clásico.",
            note="o abre el archivo con Skim (PDF) o la app predeterminada de macOS.",
            kind="shortcut",
        ),
        Item(
            category="Archivos",
            keys="Finder: / · f · z",
            title="Sequoia Finder: filtrar y buscar",
            desc="/ filtra en vivo, f busca recursivamente (fd + fzf) y z salta con zoxide + fzf.",
            note="Esc limpia el filtro activo dentro de Sequoia Finder.",
            kind="shortcut",
        ),
        Item(
            category="Archivos",
            keys="Finder: n / r / d",
            title="Sequoia Finder: crear, renombrar, Papelera",
            desc="n crea archivo (o carpeta terminando en /), r renombra y d envía a la Papelera de macOS.",
            note="Usa /usr/bin/trash para borrar de forma segura.",
            kind="shortcut",
        ),
        Item(
            category="Archivos",
            keys="Finder: y/x/c · m",
            title="Sequoia Finder: copiar, cortar, pegar",
            desc="y copia, x corta, c pega y m marca o desmarca elementos para selección múltiple.",
            note="Dentro de Sequoia Finder (Alt+E o f).",
            kind="shortcut",
        ),
        Item(
            category="Archivos",
            keys="Finder: b / p / . / s",
            title="Sequoia Finder: paneles, ocultos y orden",
            desc="b oculta/muestra barra lateral, p el preview, . archivos ocultos y s cambia el orden.",
            note="Ordena por nombre, fecha, tamaño o tipo (siempre carpetas primero).",
            kind="shortcut",
        ),
        Item(
            category="Archivos",
            keys="Finder: Y / t / ?",
            title="Sequoia Finder: ruta, shell y ayuda",
            desc="Y copia la ruta absoluta, t abre una shell en esa carpeta y ? muestra todos los atajos.",
            note="q sale (y si abriste con `f`, te deja en la última carpeta visitada).",
            kind="shortcut",
        ),
        Item(
            category="Archivos",
            keys="Finder: a / Clic der.",
            title="Sequoia Finder: menú de acciones",
            desc="Abre el menú contextual estilo Finder con todas las herramientas nativas de macOS.",
            note="Muévete con j/k y Enter, o presiona directamente la tecla mostrada.",
            kind="shortcut",
        ),
        Item(
            category="Archivos",
            keys="Finder: A / S",
            title="Sequoia Finder: AirDrop y Compartir",
            desc="A envía los archivos seleccionados por AirDrop; S abre la hoja nativa Compartir de macOS.",
            note="Funciona con un archivo o selección múltiple (m) vía bridge nativo AppKit.",
            kind="shortcut",
        ),
        Item(
            category="Archivos",
            keys="Finder: w / i",
            title="Sequoia Finder: Abrir con / Información",
            desc="w lista las apps de macOS compatibles para abrir el archivo; i muestra Obtener información.",
            note="En carpetas, i calcula el tamaño total en segundo plano (du -sh).",
            kind="shortcut",
        ),
        Item(
            category="Archivos",
            keys="Finder: T",
            title="Sequoia Finder: etiquetas de color",
            desc="Aplica o quita las 7 etiquetas nativas de color de macOS Finder (1–7 o Espacio; 0 limpia).",
            note="Se guardan en com.apple.metadata:_kMDItemUserTags y se sincronizan con Finder.",
            kind="shortcut",
        ),
        Item(
            category="Archivos",
            keys="Finder: D / Z / K",
            title="Sequoia Finder: duplicar, zip y alias",
            desc="D duplica, Z comprime en .zip (o descomprime si es .zip/.tar) y K crea un alias (symlink).",
            note="Usa ditto/tar nativos de macOS para conservar recursos.",
            kind="shortcut",
        ),
        Item(
            category="Archivos",
            keys="Finder: C",
            title="Sequoia Finder: copiar archivo (Cmd+V)",
            desc="Coloca el archivo real en el portapapeles de macOS para pegarlo con Cmd+V en cualquier app.",
            note="Útil para pegar PDFs o imágenes en correo, navegador, Slack o Finder.",
            kind="shortcut",
        ),
        Item(
            category="Archivos",
            keys="mkdir -p <ruta>",
            title="Crear carpeta (y subcarpetas)",
            desc="Crea la carpeta indicada dentro del directorio actual (crea rutas anidadas).",
            note="Ejemplo: proyectos/2026/notas",
            kind="prompt",
            prompt_label="Nueva carpeta (ruta): ",
            run_cmd="__MKDIR__",
            copy_text="mkdir -p ",
            background=True,
        ),
        Item(
            category="Archivos",
            keys="touch <archivo>",
            title="Crear archivo vacío",
            desc="Crea un archivo nuevo en el directorio actual (crea carpetas padre si faltan).",
            note="Ejemplo: notas/idea.md",
            kind="prompt",
            prompt_label="Nuevo archivo (ruta): ",
            run_cmd="__TOUCH__",
            copy_text="touch ",
            background=True,
        ),
        Item(
            category="Archivos",
            keys="Cmd + Shift + N",
            title="Nueva carpeta en Finder",
            desc="Crea una carpeta nueva en la ventana activa de Finder.",
            kind="shortcut",
        ),
        Item(
            category="Archivos",
            keys="ls",
            title="Listar archivos (eza)",
            desc="Lista la carpeta actual con iconos y colores (alias de eza en .zshrc).",
            kind="cmd",
            run_cmd="eza --color=always --icons=always",
            pause=True,
        ),
        Item(
            category="Archivos",
            keys="ls -la",
            title="Listar todo con ocultos",
            desc="Muestra permisos, tamaños y archivos ocultos usando eza.",
            kind="cmd",
            run_cmd="eza -la --color=always --icons=always",
            pause=True,
        ),
        Item(
            category="Archivos",
            keys="cat <archivo>",
            title="Ver archivo con sintaxis (bat)",
            desc="Muestra contenido con números de línea y colores (alias de bat en .zshrc).",
            kind="shortcut",
            copy_text="bat ",
        ),
        Item(
            category="Archivos",
            keys="open .",
            title="Abrir carpeta actual en Finder",
            desc="Abre el directorio donde se ejecutó `comandos` en Finder.",
            kind="cmd",
            run_cmd="open .",
            background=True,
        ),
        Item(
            category="Archivos",
            keys="fd <texto>",
            title="Buscar archivos rápido (fd)",
            desc="Encuentra archivos o carpetas por nombre ignorando .gitignore.",
            kind="prompt",
            prompt_label="Buscar archivo (fd): ",
            run_cmd="fd --color=always {arg}",
            copy_text="fd ",
            pause=True,
        ),
        Item(
            category="Archivos",
            keys='rg "<texto>"',
            title="Buscar texto en archivos (rg)",
            desc="Busca coincidencias dentro del contenido de los archivos con ripgrep.",
            kind="prompt",
            prompt_label="Buscar texto (rg): ",
            run_cmd="rg --color=always -n {arg}",
            copy_text="rg ",
            pause=True,
        ),
        Item(
            category="Archivos",
            keys="cp -r <orig> <dest>",
            title="Copiar carpeta recursivo",
            desc="Copia un directorio completo y todo su contenido al destino.",
            kind="shortcut",
            copy_text="cp -r ",
        ),
        Item(
            category="Archivos",
            keys="mv <orig> <dest>",
            title="Mover o renombrar",
            desc="Mueve un archivo/carpeta a otra ruta o cambia su nombre.",
            kind="shortcut",
            copy_text="mv ",
        ),
        Item(
            category="Archivos",
            keys="rm -ri <ruta>",
            title="Borrar pidiendo confirmación",
            desc="Elimina archivos o carpetas preguntando antes de borrar cada elemento.",
            kind="shortcut",
            copy_text="rm -ri ",
        ),
        Item(
            category="Archivos",
            keys="Cmd + Shift + .",
            title="Mostrar ocultos en Finder",
            desc="Alterna la visibilidad de archivos y carpetas que empiezan por punto.",
            kind="shortcut",
        ),
        Item(
            category="Archivos",
            keys="Cmd + Opt + C",
            title="Copiar ruta en Finder",
            desc="Copia la ruta absoluta del archivo o carpeta seleccionada.",
            kind="shortcut",
        ),
        Item(
            category="Archivos",
            keys="Cmd + Opt + V",
            title="Mover (cortar y pegar)",
            desc="Después de copiar con Cmd+C en Finder, mueve el archivo en lugar de duplicarlo.",
            kind="shortcut",
        ),
        # ── Mi Mac (Scripts Sequoia) ─────────────────────────────────────
        Item(
            category="Mi Mac",
            keys="Alt + W / walnext",
            title="Rotar wallpaper y Pywal16",
            desc="Cambia el fondo y actualiza Kitty, JankyBorders, Neovim, btop y Übersicht.",
            note="Usa `walnext --dynamic` para extraer paleta clara del fondo.",
            kind="cmd",
            run_cmd="$HOME/Scripts/set_wallpaper.sh",
            background=True,
        ),
        Item(
            category="Mi Mac",
            keys="Alt + D / readmode",
            title="Modo Lectura (B/N)",
            desc="Activa o desactiva el filtro de escala de grises nativo de macOS.",
            kind="cmd",
            run_cmd="$HOME/Scripts/toggle_reading_mode.sh toggle",
            background=True,
        ),
        Item(
            category="Mi Mac",
            keys="pomo toggle",
            title="Pomodoro: iniciar / pausar",
            desc="Alterna el temporizador Pomodoro (ciclos 25 / 5 / 15 min).",
            kind="cmd",
            run_cmd="$HOME/Scripts/pomodoro.py toggle",
            background=True,
        ),
        Item(
            category="Mi Mac",
            keys="pomo status",
            title="Pomodoro: ver estado",
            desc="Muestra el estado y tiempo restante del Pomodoro actual.",
            kind="cmd",
            run_cmd="$HOME/Scripts/pomodoro.py status",
            background=True,
        ),
        Item(
            category="Mi Mac",
            keys="Alt + B",
            title="Modo Lock redes en Chrome",
            desc="Activa o desactiva el bloqueo de distracciones en Chrome.",
            kind="cmd",
            run_cmd="$HOME/Scripts/widgets/actions.sh lock-toggle",
            background=True,
        ),
        Item(
            category="Mi Mac",
            keys="Alt + Y",
            title="Buscar audio de YouTube",
            desc="Busca y elige audio de YouTube (top 3, sin video ni anuncios).",
            kind="cmd",
            run_cmd="$HOME/Scripts/widgets/actions.sh yt-search-pick",
            background=True,
        ),
        Item(
            category="Mi Mac",
            keys="Alt + Shift + Y",
            title="Pausar / reanudar YouTube",
            desc="Alterna reproducción/pausa del daemon local de audio de YouTube.",
            kind="cmd",
            run_cmd="$HOME/Scripts/widgets/actions.sh yt-toggle",
            background=True,
        ),
        Item(
            category="Mi Mac",
            keys="Alt + M",
            title="Recorte OCR (kandly-snip)",
            desc="Captura una región de pantalla para reconocer ecuación offline.",
            kind="cmd",
            run_cmd="$HOME/.local/bin/kandly-snip",
            background=True,
        ),
        Item(
            category="Mi Mac",
            keys="Alt + Shift + M",
            title="Dictado rápido (kandly)",
            desc="Activa el dictado por voz de Kandly.",
            kind="cmd",
            run_cmd="$HOME/.local/bin/kandly-dictate",
            background=True,
        ),
        Item(
            category="Mi Mac",
            keys="desktop-hide",
            title="Ocultar iconos escritorio",
            desc="Oculta los iconos del escritorio en Finder para despejar el fondo.",
            kind="cmd",
            run_cmd="defaults write com.apple.finder CreateDesktop -bool false && killall Finder",
            background=True,
        ),
        Item(
            category="Mi Mac",
            keys="desktop-show",
            title="Mostrar iconos escritorio",
            desc="Vuelve a mostrar los iconos del escritorio en Finder.",
            kind="cmd",
            run_cmd="defaults write com.apple.finder CreateDesktop -bool true && killall Finder",
            background=True,
        ),
        Item(
            category="Mi Mac",
            keys="btop",
            title="Monitor de sistema (btop)",
            desc="Abre btop (CPU, RAM, disco, red) con el tema Pywal actual.",
            kind="cmd",
            run_cmd="btop",
            pause=False,
        ),
        Item(
            category="Mi Mac",
            keys="fastfetch",
            title="Resumen del sistema",
            desc="Muestra información de hardware, macOS y tema en terminal.",
            kind="cmd",
            run_cmd="fastfetch",
            pause=True,
        ),
        Item(
            category="Mi Mac",
            keys="piano",
            title="Abrir Piano Studio",
            desc="Lanza `piano-studio` mediante `uv run`.",
            kind="cmd",
            run_cmd='uv run --project "$HOME/Documents/piano-studio" piano-studio',
            pause=False,
        ),
        # ── IA & Git ─────────────────────────────────────────────────────
        Item(
            category="IA & Git",
            keys="Alt + G / agy",
            title="Antigravity CLI interactivo",
            desc="Inicia una sesión interactiva de IA en terminal (alias `ag` y `ai`).",
            kind="cmd",
            run_cmd="agy",
            pause=False,
        ),
        Item(
            category="IA & Git",
            keys='ask "<pregunta>"',
            title="Consulta rápida a IA",
            desc="Envía una pregunta puntual a `agy -p` sin abrir sesión completa.",
            kind="prompt",
            prompt_label="Pregunta para agy: ",
            run_cmd="agy -p {arg}",
            copy_text='ask ""',
            pause=True,
        ),
        Item(
            category="IA & Git",
            keys="gdiff",
            title="Revisar git diff con IA",
            desc="Analiza el `git diff` actual (o staged) en español usando `agy`.",
            kind="cmd",
            run_cmd=(
                'diff_out=$(git diff); '
                '[ -z "$diff_out" ] && diff_out=$(git diff --staged); '
                'if [ -z "$diff_out" ]; then echo "No hay cambios en git diff ni en staged."; '
                'else printf "%s\\n" "$diff_out" | agy -p '
                '"Revisa este git diff de forma concisa en español: posibles bugs, mejoras y resumen breve."; fi'
            ),
            copy_text="gdiff",
            pause=True,
        ),
        Item(
            category="IA & Git",
            keys="lg",
            title="Abrir LazyGit",
            desc="Interfaz visual en terminal para staging, commits, ramas y diffs.",
            kind="cmd",
            run_cmd="lazygit",
            pause=False,
        ),
        Item(
            category="IA & Git",
            keys="git status -s",
            title="Estado corto de Git",
            desc="Muestra archivos modificados y sin seguimiento de forma compacta.",
            kind="cmd",
            run_cmd="git status -s",
            pause=True,
        ),
        Item(
            category="IA & Git",
            keys="git diff",
            title="Ver cambios (git diff)",
            desc="Muestra las líneas modificadas pendientes de commit.",
            kind="cmd",
            run_cmd="git diff",
            pause=True,
        ),
        Item(
            category="IA & Git",
            keys="git log --oneline -n 15",
            title="Historial compacto",
            desc="Muestra los últimos 15 commits en una línea cada uno.",
            kind="cmd",
            run_cmd="git log --oneline -n 15",
            pause=True,
        ),
        Item(
            category="IA & Git",
            keys="git log --oneline --graph --all -n 20",
            title="Árbol visual de commits",
            desc="Grafica las ramas y commits recientes de todo el repositorio.",
            kind="cmd",
            run_cmd="git log --oneline --graph --all -n 20",
            pause=True,
        ),
        Item(
            category="IA & Git",
            keys="git branch -a",
            title="Listar ramas (local/remoto)",
            desc="Muestra todas las ramas locales y remotas disponibles.",
            kind="cmd",
            run_cmd="git branch -a",
            pause=True,
        ),
        Item(
            category="IA & Git",
            keys="git switch <rama>",
            title="Cambiar de rama",
            desc="Cambia el directorio de trabajo a una rama existente.",
            kind="shortcut",
            copy_text="git switch ",
        ),
        Item(
            category="IA & Git",
            keys="git switch -c <nueva-rama>",
            title="Crear rama y cambiar",
            desc="Crea una nueva rama desde HEAD y cambia inmediatamente a ella.",
            kind="shortcut",
            copy_text="git switch -c ",
        ),
        Item(
            category="IA & Git",
            keys="git merge <rama>",
            title="Fusionar rama",
            desc="Integra los commits de `<rama>` dentro de tu rama actual.",
            kind="shortcut",
            copy_text="git merge ",
        ),
        Item(
            category="IA & Git",
            keys="git pull --rebase",
            title="Traer cambios con rebase",
            desc="Descarga cambios remotos y reaplica tus commits locales encima.",
            kind="cmd",
            run_cmd="git pull --rebase",
            pause=True,
        ),
        Item(
            category="IA & Git",
            keys="git push -u origin <rama>",
            title="Subir rama (upstream)",
            desc="Publica la rama en origin y la deja rastreada para futuros push/pull.",
            kind="shortcut",
            copy_text="git push -u origin ",
        ),
        Item(
            category="IA & Git",
            keys="git stash",
            title="Guardar cambios temporal",
            desc="Apila cambios sin commitear para dejar el árbol limpio.",
            note="Usa `git stash pop` para recuperarlos después.",
            kind="cmd",
            run_cmd="git stash",
            pause=True,
        ),
        Item(
            category="IA & Git",
            keys="git stash pop",
            title="Recuperar último stash",
            desc="Aplica y elimina de la pila el último stash guardado.",
            kind="cmd",
            run_cmd="git stash pop",
            pause=True,
        ),
        Item(
            category="IA & Git",
            keys="git stash list",
            title="Ver lista de stashes",
            desc="Muestra todos los snapshots temporales guardados en stash.",
            kind="cmd",
            run_cmd="git stash list",
            pause=True,
        ),
        Item(
            category="IA & Git",
            keys="git restore <archivo>",
            title="Descartar cambios locales",
            desc="Restaura un archivo al último commit, descartando cambios sin stage.",
            kind="shortcut",
            copy_text="git restore ",
        ),
        Item(
            category="IA & Git",
            keys="git restore --staged <archivo>",
            title="Sacar de staging",
            desc="Quita un archivo del área de stage sin borrar tus ediciones.",
            kind="shortcut",
            copy_text="git restore --staged ",
        ),
        Item(
            category="IA & Git",
            keys="git reset --soft HEAD~1",
            title="Deshacer último commit",
            desc="Revierte el último commit manteniendo los cambios en staging.",
            kind="shortcut",
        ),
        Item(
            category="IA & Git",
            keys="git commit --amend --no-edit",
            title="Añadir al último commit",
            desc="Incluye los cambios staged en el último commit sin cambiar su mensaje.",
            kind="shortcut",
        ),
        Item(
            category="IA & Git",
            keys="git cherry-pick <hash>",
            title="Copiar commit específico",
            desc="Aplica en tu rama actual un commit puntual de otra rama.",
            kind="shortcut",
            copy_text="git cherry-pick ",
        ),
        Item(
            category="IA & Git",
            keys="git remote -v",
            title="Ver remotos configurados",
            desc="Muestra las URLs de fetch y push de los repositorios remotos.",
            kind="cmd",
            run_cmd="git remote -v",
            pause=True,
        ),
        Item(
            category="IA & Git",
            keys="git clone <url>",
            title="Clonar repositorio",
            desc="Descarga una copia completa de un repositorio remoto.",
            kind="shortcut",
            copy_text="git clone ",
        ),
        Item(
            category="IA & Git",
            keys="gh pr status",
            title="Estado de Pull Requests",
            desc="Consulta PRs abiertos, asignados o creados con GitHub CLI (`gh`).",
            kind="cmd",
            run_cmd="gh pr status",
            pause=True,
        ),
        Item(
            category="IA & Git",
            keys='git add -A && git commit -m "msg"',
            title="Guardar todo en un commit",
            desc="Prepara todos los cambios del repo y crea un commit nuevo.",
            kind="shortcut",
        ),
        Item(
            category="IA & Git",
            keys="stow -v -t ~ <paquete>",
            title="Enlazar dotfiles (GNU Stow)",
            desc="Crea symlinks desde ~/Documents/Linux hacia ~ para un paquete.",
            note="Ejemplo dentro del repo: stow -v -t ~ aerospace scripts zsh",
            kind="shortcut",
            copy_text="stow -v -t ~ ",
        ),
        # ── Notas & Nvim (LazyVim + Obsidian + Typst + Kandly) ───────────
        Item(
            category="Notas & Nvim",
            keys="<leader>t  (.typ)",
            title="Abrir PDF compilado (Typst)",
            desc="Abre el PDF compilado automáticamente por tinymist en Sioyek o Skim.",
            kind="shortcut",
        ),
        Item(
            category="Notas & Nvim",
            keys="<leader>kp  (.md)",
            title="Abrir PDF hermano en Skim",
            desc="Busca el PDF con el mismo nombre (o frontmatter) y lo abre en Skim.",
            kind="shortcut",
        ),
        Item(
            category="Notas & Nvim",
            keys="<leader>ch  (.md)",
            title="Marcar checkbox (Obsidian)",
            desc="Alterna entre [ ] y [x] en la tarea actual.",
            kind="shortcut",
        ),
        Item(
            category="Notas & Nvim",
            keys="<leader>kl",
            title="Apple Pencil → LaTeX",
            desc="Captura un trazo desde iPad e inserta la ecuación LaTeX (`:KandlyLatex`).",
            kind="shortcut",
            copy_text=":KandlyLatex",
        ),
        Item(
            category="Notas & Nvim",
            keys="<leader>kt",
            title="Apple Pencil → TikZ",
            desc="Captura un diagrama desde iPad e inserta código TikZ (`:KandlyTikz`).",
            kind="shortcut",
            copy_text=":KandlyTikz",
        ),
        Item(
            category="Notas & Nvim",
            keys="<leader>ks",
            title="Apple Pencil → SVG",
            desc="Captura un trazo desde iPad e inserta SVG (`:KandlySvg`).",
            kind="shortcut",
            copy_text=":KandlySvg",
        ),
        Item(
            category="Notas & Nvim",
            keys=":WalReload",
            title="Recargar paleta en Neovim",
            desc="Vuelve a aplicar los colores de Pywal16 dentro de Neovim.",
            kind="shortcut",
        ),
        Item(
            category="Notas & Nvim",
            keys="nvim ~/Notes",
            title="Abrir bóveda personal",
            desc="Abre tu bóveda de Obsidian ~/Notes directamente en Neovim.",
            kind="cmd",
            run_cmd='nvim "$HOME/Notes"',
            pause=False,
        ),
        # ── macOS (Sistema & Teclado LatAm) ──────────────────────────────
        Item(
            category="macOS",
            keys="Cmd + Space",
            title="Abrir Raycast / Spotlight",
            desc="Lanzador rápido para apps, portapapeles, cálculos y comandos.",
            note="Raycast está ejecutándose en tu Mac.",
            kind="shortcut",
        ),
        Item(
            category="macOS",
            keys="Cmd + Shift + 4",
            title="Captura de selección",
            desc="Guarda un recorte de pantalla; añade Ctrl para copiar al portapapeles.",
            kind="shortcut",
        ),
        Item(
            category="macOS",
            keys="Cmd + Shift + 5",
            title="Panel captura / video",
            desc="Abre los controles de captura de pantalla y grabación de video.",
            kind="shortcut",
        ),
        Item(
            category="macOS",
            keys="Cmd + Ctrl + Q",
            title="Bloquear pantalla",
            desc="Bloquea la sesión de macOS inmediatamente.",
            kind="shortcut",
        ),
        Item(
            category="macOS",
            keys="Cmd + Tab / Cmd + `",
            title="Cambiar app / ventana",
            desc="Cmd+Tab cambia entre apps; Cmd+` alterna ventanas de la misma app.",
            kind="shortcut",
        ),
        Item(
            category="macOS",
            keys="Cmd + H / Cmd + M",
            title="Ocultar / minimizar",
            desc="Oculta toda la aplicación (Cmd+H) o minimiza la ventana actual (Cmd+M).",
            kind="shortcut",
        ),
        Item(
            category="macOS",
            keys="Ctrl + Cmd + Space",
            title="Emojis y símbolos",
            desc="Abre el selector de emojis, flechas y símbolos matemáticos.",
            kind="shortcut",
        ),
        Item(
            category="macOS",
            keys="Option (der) + Q / 2",
            title="Escribir @ en teclado LatAm",
            desc="Usa Option DERECHO para símbolos especiales (@, \\, [, ], {, }).",
            note="En Kitty, Option IZQUIERDO está reservado como tecla Alt para atajos.",
            kind="shortcut",
        ),
        Item(
            category="macOS",
            keys="pbcopy / pbpaste",
            title="Portapapeles en terminal",
            desc="Ejemplo: `pwd | pbcopy` copia la ruta actual; `pbpaste` la imprime.",
            kind="shortcut",
            copy_text="pwd | pbcopy",
        ),
        # ── Python & C (Estructuras y Sintaxis) ──────────────────────────
        Item(
            category="Python & C",
            keys="Py: list / dict / set / tuple",
            title="Estructuras básicas",
            desc='xs = [1, 2]; d = {"k": 1}; s = {1, 2}; t = (1, 2)',
            note="Lista mutable, tupla inmutable, set sin duplicados, dict búsqueda O(1).",
            kind="shortcut",
            copy_text='xs = [1, 2]\nd = {"k": 1}\ns = {1, 2}\nt = (1, 2)',
            example=(
                "xs = [1, 2]\n"
                "xs.append(3)\n"
                'd = {"a": 1, "b": 2}\n'
                "s = {1, 2, 2, 3}\n"
                "t = (10, 20)\n"
                'print(xs, d["b"], s, t[0])'
            ),
            output="[1, 2, 3] 2 {1, 2, 3} 10",
        ),
        Item(
            category="Python & C",
            keys="Py: comprensión lista/dict",
            title="List / dict comprehension",
            desc="[x*2 for x in xs if x > 0]  |  {k: v for k, v in items}",
            kind="shortcut",
            copy_text="[x for x in items if cond]",
            example=(
                "nums = [-1, 2, 3, 4]\n"
                "dobles = [x * 2 for x in nums if x > 0]\n"
                "cuad = {x: x ** 2 for x in (2, 3)}\n"
                "print(dobles)\n"
                "print(cuad)"
            ),
            output="[4, 6, 8]\n{2: 4, 3: 9}",
        ),
        Item(
            category="Python & C",
            keys="Py: for + enumerate / zip",
            title="Iteración con índice / pares",
            desc="for i, val in enumerate(xs):  |  for a, b in zip(xs, ys):",
            kind="shortcut",
            copy_text="for i, val in enumerate(xs):\n    ",
            example=(
                'frutas = ["uva", "pera"]\n'
                "precios = [30, 25]\n"
                "for i, (f, p) in enumerate(zip(frutas, precios), 1):\n"
                '    print(f"{i}. {f}: ${p}")'
            ),
            output="1. uva: $30\n2. pera: $25",
        ),
        Item(
            category="Python & C",
            keys="Py: slicing xs[ini:fin:paso]",
            title="Rebanado de secuencias",
            desc="xs[:3] (primeros 3), xs[-1] (último), xs[::-1] (invertir).",
            kind="shortcut",
            copy_text="xs[start:stop:step]",
            example=(
                "xs = [10, 20, 30, 40, 50]\n"
                "print(xs[:3])\n"
                "print(xs[-2:])\n"
                "print(xs[::-1])"
            ),
            output="[10, 20, 30]\n[40, 50]\n[50, 40, 30, 20, 10]",
        ),
        Item(
            category="Python & C",
            keys="Py: def / lambda / tipado",
            title="Funciones y type hints",
            desc="def suma(a: int, b: int = 0) -> int: return a + b  |  f = lambda x: x * 2",
            kind="shortcut",
            copy_text="def func(a: int, b: int = 0) -> int:\n    return a + b",
            example=(
                "def suma(a: int, b: int = 10) -> int:\n"
                "    return a + b\n"
                "\n"
                "doble = lambda x: x * 2\n"
                "print(suma(5), suma(5, 3), doble(7))"
            ),
            output="15 8 14",
        ),
        Item(
            category="Python & C",
            keys="Py: class / @dataclass",
            title="Clases y dataclasses",
            desc="@dataclass class Punto: x: float; y: float",
            note="Genera automáticamente __init__, __repr__ y ==.",
            kind="shortcut",
            copy_text="from dataclasses import dataclass\n\n@dataclass\nclass Punto:\n    x: float\n    y: float",
            example=(
                "from dataclasses import dataclass\n"
                "\n"
                "@dataclass\n"
                "class Punto:\n"
                "    x: float\n"
                "    y: float\n"
                "\n"
                "p = Punto(3.0, 4.0)\n"
                "print(p, p == Punto(3.0, 4.0))"
            ),
            output="Punto(x=3.0, y=4.0) True",
        ),
        Item(
            category="Python & C",
            keys="Py: with open(...)",
            title="Lectura / escritura de archivo",
            desc='with open("archivo.txt", "r", encoding="utf-8") as f: texto = f.read()',
            kind="shortcut",
            copy_text='with open("archivo.txt", "r", encoding="utf-8") as f:\n    texto = f.read()',
            example=(
                'with open("nota.txt", "w", encoding="utf-8") as f:\n'
                '    f.write("Hola macOS")\n'
                "\n"
                'with open("nota.txt", "r", encoding="utf-8") as f:\n'
                "    print(f.read())"
            ),
            output="Hola macOS",
        ),
        Item(
            category="Python & C",
            keys="Py: try / except / finally",
            title="Manejo de excepciones",
            desc="try: ... except ValueError as e: ... finally: ...",
            kind="shortcut",
            copy_text="try:\n    pass\nexcept ValueError as e:\n    print(e)\nfinally:\n    pass",
            example=(
                "try:\n"
                '    n = int("abc")\n'
                "except ValueError as e:\n"
                '    print("Error:", e)\n'
                "finally:\n"
                '    print("Limpieza lista")'
            ),
            output="Error: invalid literal for int() with base 10: 'abc'\nLimpieza lista",
        ),
        Item(
            category="Python & C",
            keys="Py: f-strings",
            title="Formato de cadenas",
            desc='f"{val:.2f}" (2 dec.), f"{n:,}" (miles), f"{x=}" (debug rápido).',
            kind="shortcut",
            copy_text='f"{val:.2f}"',
            example=(
                "pi, n, x = 3.14159, 12500, 42\n"
                'print(f"pi={pi:.2f} | n={n:,} | {x=}")'
            ),
            output="pi=3.14 | n=12,500 | x=42",
        ),
        Item(
            category="Python & C",
            keys="Py: venv / uv",
            title="Entorno virtual y ejecución",
            desc="python3 -m venv .venv && source .venv/bin/activate  (o `uv run script.py`).",
            kind="shortcut",
            copy_text="python3 -m venv .venv && source .venv/bin/activate",
            example=(
                "python3 -m venv .venv\n"
                "source .venv/bin/activate\n"
                "python3 --version\n"
                "# Alternativa directa:\n"
                "uv run script.py"
            ),
            output="(.venv) $ python3 --version\nPython 3.15.3",
        ),
        Item(
            category="Python & C",
            keys="C: plantilla main",
            title="Estructura base de programa C",
            desc="#include <stdio.h>  +  int main(int argc, char **argv) { return 0; }",
            kind="shortcut",
            copy_text="#include <stdio.h>\n\nint main(void) {\n    return 0;\n}\n",
            example=(
                "#include <stdio.h>\n"
                "\n"
                "int main(int argc, char **argv) {\n"
                '    printf("Args: %d (%s)\\n", argc, argv[0]);\n'
                "    return 0;\n"
                "}"
            ),
            output="Args: 1 (./main)",
        ),
        Item(
            category="Python & C",
            keys="C: punteros * y &",
            title="Direcciones y desreferencia",
            desc="int x = 10; int *p = &x; *p = 20;",
            note="& obtiene la dirección de memoria; * accede al valor apuntado.",
            kind="shortcut",
            copy_text="int x = 10;\nint *p = &x;\n*p = 20;",
            example=(
                "int x = 10;\n"
                "int *p = &x;\n"
                "*p = 25;\n"
                'printf("x=%d *p=%d\\n", x, *p);'
            ),
            output="x=25 *p=25",
        ),
        Item(
            category="Python & C",
            keys="C: struct + typedef",
            title="Estructuras de datos",
            desc="typedef struct { double x, y; } Punto; Punto p = {1.0, 2.0};",
            note="Usa p.x en valor y p->x cuando manejas un puntero a struct.",
            kind="shortcut",
            copy_text="typedef struct {\n    double x, y;\n} Punto;\n",
            example=(
                "typedef struct {\n"
                "    double x, y;\n"
                "} Punto;\n"
                "\n"
                "Punto p = {3.0, 4.0};\n"
                "Punto *ptr = &p;\n"
                'printf("(%.1f, %.1f)\\n", p.x, ptr->y);'
            ),
            output="(3.0, 4.0)",
        ),
        Item(
            category="Python & C",
            keys="C: memoria dinámica",
            title="malloc / calloc / free",
            desc="int *a = malloc(n * sizeof *a); if (!a) return 1; ... free(a);",
            note="Incluye <stdlib.h>. También disponibles calloc y realloc.",
            kind="shortcut",
            copy_text="int *a = malloc(n * sizeof *a);\nif (!a) return 1;\nfree(a);",
            example=(
                "#include <stdlib.h>\n"
                "int *a = malloc(3 * sizeof *a);\n"
                "if (!a) return 1;\n"
                "for (int i = 0; i < 3; i++) a[i] = i + 7;\n"
                'printf("%d %d %d\\n", a[0], a[1], a[2]);\n'
                "free(a);"
            ),
            output="7 8 9",
        ),
        Item(
            category="Python & C",
            keys="C: for / while / switch",
            title="Control de flujo",
            desc="for (size_t i = 0; i < n; i++) {}  |  switch (c) { case 1: break; default: break; }",
            kind="shortcut",
            copy_text="for (size_t i = 0; i < n; i++) {\n    \n}",
            example=(
                "for (size_t i = 0; i < 3; i++) {\n"
                "    switch (i) {\n"
                '        case 0: printf("cero "); break;\n'
                '        default: printf("%zu ", i); break;\n'
                "    }\n"
                "}"
            ),
            output="cero 1 2",
        ),
        Item(
            category="Python & C",
            keys="C: arrays y strings",
            title="Cadenas terminadas en '\\0'",
            desc='char s[32] = "hola"; usa strlen, snprintf y strcmp (<string.h>).',
            kind="shortcut",
            copy_text='char s[32] = "hola";',
            example=(
                "#include <string.h>\n"
                'char s[32] = "hola";\n'
                'printf("len=%zu cmp=%d\\n",\n'
                '       strlen(s), strcmp(s, "hola"));'
            ),
            output="len=4 cmp=0",
        ),
        Item(
            category="Python & C",
            keys="C: printf / scanf formatos",
            title="Especificadores de formato",
            desc="%d (int), %ld (long), %zu (size_t), %.2f (double), %s (str), %p (puntero).",
            kind="shortcut",
            copy_text='printf("%d\\n", x);',
            example=(
                "int d = 42;\n"
                "double f = 3.1415;\n"
                "size_t z = sizeof(d);\n"
                'printf("d=%d f=%.2f zu=%zu s=%s\\n",\n'
                '       d, f, z, "ok");'
            ),
            output="d=42 f=3.14 zu=4 s=ok",
        ),
        Item(
            category="Python & C",
            keys="C: archivos FILE*",
            title="Abrir y cerrar archivos",
            desc='FILE *f = fopen("a.txt", "r"); if (f) { ... fclose(f); }',
            kind="shortcut",
            copy_text='FILE *f = fopen("a.txt", "r");\nif (f) {\n    fclose(f);\n}',
            example=(
                'FILE *f = fopen("dato.txt", "w");\n'
                "if (f) {\n"
                '    fprintf(f, "Valor: %d\\n", 99);\n'
                "    fclose(f);\n"
                "}"
            ),
            output="(crea dato.txt con:)\nValor: 99",
        ),
        Item(
            category="Python & C",
            keys="C: compilar (clang/gcc)",
            title="Compilar con warnings y C17",
            desc="clang -Wall -Wextra -O2 -std=c17 main.c -o main && ./main",
            note="En macOS `gcc` es un alias de Apple Clang.",
            kind="shortcut",
            copy_text="clang -Wall -Wextra -O2 -std=c17 main.c -o main && ./main",
            example=(
                "clang -Wall -Wextra -O2 -std=c17 \\\n"
                "  main.c -o main\n"
                "./main"
            ),
            output="(sin warnings)\nHola desde C17!",
        ),
    ]
    items.extend(_load_custom_items())
    return items


def _copy_to_clipboard(text: str) -> Tuple[bool, str]:
    try:
        proc = subprocess.run(
            ["pbcopy"],
            input=text.encode("utf-8"),
            capture_output=True,
            timeout=5,
        )
        if proc.returncode == 0:
            preview = text if len(text) <= 44 else text[:41] + "..."
            return True, f"✓ Copiado: {preview}"
        return False, "No se pudo copiar con pbcopy"
    except (OSError, subprocess.SubprocessError) as exc:
        return False, f"Error pbcopy: {exc}"


def _short_cwd() -> str:
    home = str(Path.home())
    cwd = os.getcwd()
    if cwd == home:
        return "~"
    if cwd.startswith(home + os.sep):
        return "~" + cwd[len(home):]
    return cwd


def _safe_addstr(win: "curses._CursesWindow", y: int, x: int, text: str, attr: int = 0) -> None:
    max_y, max_x = win.getmaxyx()
    if y < 0 or y >= max_y or x >= max_x:
        return
    if x < 0:
        text = text[-x:]
        x = 0
    avail = max_x - x - 1
    if avail <= 0:
        return
    clipped = text[:avail]
    try:
        win.addstr(y, x, clipped, attr)
    except curses.error:
        pass


def _wrap_text(text: str, width: int, max_lines: int) -> List[str]:
    if width <= 4 or max_lines <= 0:
        return []
    words = text.split()
    if not words:
        return []
    lines: List[str] = []
    cur = words[0]
    for w in words[1:]:
        if len(cur) + 1 + len(w) <= width:
            cur += " " + w
        else:
            lines.append(cur)
            cur = w
            if len(lines) >= max_lines:
                break
    if len(lines) < max_lines:
        lines.append(cur)
    elif len(lines) == max_lines and lines[-1] != cur:
        lines[-1] = lines[-1][: max(0, width - 1)] + "…"
    return lines[:max_lines]


class App:
    def __init__(self, stdscr: "curses._CursesWindow", initial_query: str = "") -> None:
        self.stdscr = stdscr
        self.all_items: List[Item] = _build_catalog()
        self.query: str = initial_query
        self.searching: bool = False
        self.cat_index: int = 0  # 0 = Todos
        self.selected: int = 0
        self.scroll: int = 0
        self.status_msg: str = ""
        self.status_is_err: bool = False
        self.filtered: List[Item] = []
        self._init_colors()
        self.apply_filter()

    def _init_colors(self) -> None:
        curses.curs_set(0)
        curses.noecho()
        curses.cbreak()
        self.stdscr.keypad(True)
        if curses.has_colors():
            curses.start_color()
            try:
                curses.use_default_colors()
            except curses.error:
                pass
            # Palette tuned for Sequoia Monochrome Light (#edeef2/#282930) and dark themes
            curses.init_pair(1, -1, -1)
            curses.init_pair(2, curses.COLOR_BLUE, -1)
            curses.init_pair(3, curses.COLOR_MAGENTA, -1)
            curses.init_pair(4, curses.COLOR_RED, -1)
            self.c_normal = curses.color_pair(1)
            self.c_accent = curses.color_pair(2)
            self.c_key = curses.color_pair(3) | curses.A_BOLD
            self.c_run = curses.color_pair(4) | curses.A_BOLD
        else:
            self.c_normal = curses.A_NORMAL
            self.c_accent = curses.A_BOLD
            self.c_key = curses.A_BOLD
            self.c_run = curses.A_BOLD

    def categories(self) -> List[str]:
        cats = [ALL_CATEGORY] + list(BASE_CATEGORIES)
        has_custom = any(it.category == CUSTOM_CATEGORY or it.custom for it in self.all_items)
        if has_custom:
            cats.append(CUSTOM_CATEGORY)
        return cats

    def apply_filter(self) -> None:
        cats = self.categories()
        if self.cat_index >= len(cats):
            self.cat_index = 0
        active_cat = cats[self.cat_index]
        q_norm = _normalize(self.query.strip())

        out: List[Item] = []
        for it in self.all_items:
            if active_cat != ALL_CATEGORY:
                if active_cat == CUSTOM_CATEGORY:
                    if not it.custom and it.category != CUSTOM_CATEGORY:
                        continue
                elif it.category != active_cat:
                    continue
            if q_norm:
                hay = _normalize(" ".join([it.keys, it.title, it.desc, it.note, it.category, it.run_cmd]))
                if not all(tok in hay for tok in q_norm.split()):
                    continue
            out.append(it)

        self.filtered = out
        if not self.filtered:
            self.selected = 0
            self.scroll = 0
        else:
            self.selected = max(0, min(self.selected, len(self.filtered) - 1))

    def set_status(self, msg: str, err: bool = False) -> None:
        self.status_msg = msg
        self.status_is_err = err

    def current_item(self) -> Optional[Item]:
        if 0 <= self.selected < len(self.filtered):
            return self.filtered[self.selected]
        return None

    def _is_gallery_mode(self, max_x: int) -> bool:
        if max_x < 72:
            return False
        cats = self.categories()
        if cats[self.cat_index] == "Python & C":
            return True
        cur = self.current_item()
        return bool(cur and cur.example)

    def _list_bounds(self, max_y: int, gallery: bool = False) -> Tuple[int, int, int]:
        """Returns (list_top, list_height, detail_top)."""
        list_top = 4
        if gallery:
            detail_top = max_y - 1
            list_height = max(1, detail_top - list_top)
            return list_top, list_height, detail_top
        if max_y >= 16:
            detail_height = 5  # separator + 4 lines
        elif max_y >= 11:
            detail_height = 3  # separator + 2 lines
        else:
            detail_height = 1
        detail_top = max(list_top + 1, max_y - 1 - detail_height)
        list_height = max(1, detail_top - list_top)
        return list_top, list_height, detail_top

    def render(self) -> None:
        self.stdscr.erase()
        max_y, max_x = self.stdscr.getmaxyx()
        if max_y < 8 or max_x < 30:
            _safe_addstr(self.stdscr, 0, 0, "Ventana muy pequeña. Amplía la terminal.", self.c_run)
            self.stdscr.refresh()
            return

        cats = self.categories()
        total = len(self.all_items)
        shown = len(self.filtered)

        # Row 0: header
        title = " Comandos & Atajos · macOS "
        counter = f" {shown}/{total} "
        cwd = _short_cwd()
        mid_avail = max(0, max_x - len(title) - len(counter) - 4)
        cwd_disp = cwd if len(cwd) <= mid_avail else "…" + cwd[-(mid_avail - 1):] if mid_avail > 1 else ""
        _safe_addstr(self.stdscr, 0, 0, " " * max_x, curses.A_REVERSE)
        _safe_addstr(self.stdscr, 0, 0, title, curses.A_REVERSE | curses.A_BOLD)
        if cwd_disp:
            _safe_addstr(self.stdscr, 0, len(title) + 1, cwd_disp, curses.A_REVERSE)
        _safe_addstr(self.stdscr, 0, max_x - len(counter) - 1, counter, curses.A_REVERSE | curses.A_BOLD)

        # Row 1: category tabs (horizontally scrolled to keep active tab visible)
        tab_labels = [f" {idx}:{_short_cat(cat)} " for idx, cat in enumerate(cats)]
        max_tabs_w = max(10, max_x - 3)
        start_idx = 0
        while start_idx < self.cat_index:
            span = sum(len(lbl) for lbl in tab_labels[start_idx : self.cat_index + 1])
            if span <= max_tabs_w:
                break
            start_idx += 1
        x = 1
        if start_idx > 0:
            _safe_addstr(self.stdscr, 1, 0, "‹", self.c_accent)
        for idx in range(start_idx, len(cats)):
            label = tab_labels[idx]
            if x + len(label) >= max_x - 1:
                _safe_addstr(self.stdscr, 1, max_x - 2, "›", self.c_accent)
                break
            if idx == self.cat_index:
                _safe_addstr(self.stdscr, 1, x, label, curses.A_REVERSE | curses.A_BOLD)
            else:
                _safe_addstr(self.stdscr, 1, x, label, self.c_accent)
            x += len(label)

        # Row 2: search bar
        prefix = " Buscar (/): "
        cursor_mark = "▌" if self.searching else ""
        search_attr = self.c_key if self.searching else self.c_accent
        _safe_addstr(self.stdscr, 2, 0, prefix, search_attr)
        query_text = self.query + cursor_mark
        if not self.query and not self.searching:
            _safe_addstr(
                self.stdscr,
                2,
                len(prefix),
                "escribe / para filtrar (ej. carpeta, dividir, wifi, git)",
                self.c_accent,
            )
        else:
            _safe_addstr(self.stdscr, 2, len(prefix), query_text, self.c_normal | curses.A_BOLD)

        # Row 3: subtle divider
        _safe_addstr(self.stdscr, 3, 0, "─" * max(0, max_x - 1), self.c_accent)

        # List area (split-pane gallery mode for Python & C / items with example)
        gallery = self._is_gallery_mode(max_x)
        list_top, list_height, detail_top = self._list_bounds(max_y, gallery=gallery)
        if self.selected < self.scroll:
            self.scroll = self.selected
        elif self.selected >= self.scroll + list_height:
            self.scroll = self.selected - list_height + 1
        self.scroll = max(0, min(self.scroll, max(0, shown - list_height)))

        if gallery:
            left_w = max(28, min(40, int(max_x * 0.40)))
            div_x = left_w
            right_x = left_w + 2
            right_w = max(20, max_x - right_x - 1)

            # Vertical divider
            for row in range(list_top, max_y - 1):
                _safe_addstr(self.stdscr, row, div_x, "│", self.c_accent)

            if not self.filtered:
                _safe_addstr(self.stdscr, list_top + 1, 2, "Sin resultados.", self.c_accent)
            else:
                item_w = max(10, left_w - 4)
                for i in range(list_height):
                    idx = self.scroll + i
                    if idx >= shown:
                        break
                    it = self.filtered[idx]
                    row = list_top + i
                    is_sel = idx == self.selected
                    marker = "▸" if is_sel else ("▶" if it.kind in ("cmd", "prompt") else "·")
                    label = it.keys if len(it.keys) <= item_w else it.keys[: item_w - 1] + "…"
                    if is_sel:
                        line = f" {marker} {label:<{item_w}} "
                        _safe_addstr(
                            self.stdscr,
                            row,
                            0,
                            line[:left_w].ljust(left_w),
                            curses.A_REVERSE | curses.A_BOLD,
                        )
                    else:
                        m_attr = self.c_run if it.kind in ("cmd", "prompt") else self.c_accent
                        _safe_addstr(self.stdscr, row, 1, marker, m_attr)
                        _safe_addstr(self.stdscr, row, 3, label, self.c_normal)

            # Right gallery pane: card header + desc + numbered Example + Output
            cur = self.current_item()
            if cur is not None:
                y = list_top
                if cur.keys.startswith("Py:"):
                    lang_badge = " Python "
                elif cur.keys.startswith("C:"):
                    lang_badge = " C "
                else:
                    lang_badge = f" {_short_cat(cur.category)} "
                hint = "[c: copiar]"
                _safe_addstr(self.stdscr, y, right_x, lang_badge, curses.A_REVERSE | curses.A_BOLD)
                title_x = right_x + len(lang_badge) + 1
                title_avail = max(6, right_w - len(lang_badge) - len(hint) - 2)
                t_disp = cur.title if len(cur.title) <= title_avail else cur.title[: title_avail - 1] + "…"
                _safe_addstr(self.stdscr, y, title_x, t_disp, self.c_key)
                if len(lang_badge) + len(t_disp) + len(hint) + 3 <= right_w:
                    _safe_addstr(self.stdscr, y, right_x + right_w - len(hint), hint, self.c_accent)
                y += 1

                if y < max_y - 1:
                    desc_lines = _wrap_text(cur.desc, right_w, 2)
                    for dl in desc_lines:
                        if y >= max_y - 1:
                            break
                        _safe_addstr(self.stdscr, y, right_x, dl, self.c_normal)
                        y += 1
                if cur.note and y < max_y - 1:
                    note_lines = _wrap_text(f"Nota: {cur.note}", right_w, 1)
                    for nl in note_lines:
                        if y >= max_y - 1:
                            break
                        _safe_addstr(self.stdscr, y, right_x, nl, self.c_accent)
                        y += 1

                # Example section
                if cur.example and y + 1 < max_y - 1:
                    y += 1  # breathing room
                    ex_hdr = "─ Ejemplo "
                    ex_rule = ex_hdr + "─" * max(0, right_w - len(ex_hdr))
                    _safe_addstr(self.stdscr, y, right_x, ex_rule[:right_w], self.c_accent)
                    y += 1
                    ex_lines = cur.example.splitlines()
                    gutter_w = len(str(len(ex_lines)))
                    out_reserve = (len(cur.output.splitlines()) + 2) if cur.output else 0
                    max_ex_rows = max(1, (max_y - 1) - y - out_reserve)
                    for li, code_line in enumerate(ex_lines[:max_ex_rows], 1):
                        if y >= max_y - 1:
                            break
                        gutter = f"{li:>{gutter_w}} │ "
                        _safe_addstr(self.stdscr, y, right_x, gutter, self.c_accent)
                        code_avail = max(4, right_w - len(gutter))
                        c_disp = (
                            code_line if len(code_line) <= code_avail else code_line[: code_avail - 1] + "…"
                        )
                        _safe_addstr(self.stdscr, y, right_x + len(gutter), c_disp, self.c_normal)
                        y += 1

                # Output section
                if cur.output and y + 1 < max_y - 1:
                    y += 1
                    out_hdr = "─ Salida "
                    out_rule = out_hdr + "─" * max(0, right_w - len(out_hdr))
                    _safe_addstr(self.stdscr, y, right_x, out_rule[:right_w], self.c_accent)
                    y += 1
                    for out_line in cur.output.splitlines():
                        if y >= max_y - 1:
                            break
                        prefix_out = "▸ "
                        _safe_addstr(self.stdscr, y, right_x, prefix_out, self.c_run)
                        out_avail = max(4, right_w - len(prefix_out))
                        o_disp = (
                            out_line if len(out_line) <= out_avail else out_line[: out_avail - 1] + "…"
                        )
                        _safe_addstr(self.stdscr, y, right_x + len(prefix_out), o_disp, self.c_key)
                        y += 1
        elif not self.filtered:
            _safe_addstr(
                self.stdscr,
                list_top + 1,
                2,
                "Sin resultados. Pulsa Esc para limpiar la búsqueda.",
                self.c_accent,
            )
        else:
            show_cat_tag = (cats[self.cat_index] == ALL_CATEGORY) and max_x >= 68
            key_col = min(26, max(16, int(max_x * 0.28)))
            tag_col = 14 if show_cat_tag else 0
            title_col = max(10, max_x - key_col - tag_col - 6)

            for i in range(list_height):
                idx = self.scroll + i
                if idx >= shown:
                    break
                it = self.filtered[idx]
                row = list_top + i
                is_sel = idx == self.selected
                marker = "▶" if it.kind in ("cmd", "prompt") else "·"
                keys_s = it.keys if len(it.keys) <= key_col else it.keys[: key_col - 1] + "…"
                title_s = it.title if len(it.title) <= title_col else it.title[: title_col - 1] + "…"
                tag_s = f"[{_short_cat(it.category)}]" if show_cat_tag else ""

                if is_sel:
                    line = f" {marker} {keys_s:<{key_col}}  {title_s:<{title_col}}"
                    if show_cat_tag:
                        line += f" {tag_s:>{tag_col - 1}}"
                    _safe_addstr(self.stdscr, row, 0, line.ljust(max_x - 1), curses.A_REVERSE | curses.A_BOLD)
                else:
                    m_attr = self.c_run if it.kind in ("cmd", "prompt") else self.c_accent
                    _safe_addstr(self.stdscr, row, 1, marker, m_attr)
                    _safe_addstr(self.stdscr, row, 3, f"{keys_s:<{key_col}}", self.c_key)
                    _safe_addstr(self.stdscr, row, 3 + key_col + 2, title_s, self.c_normal)
                    if show_cat_tag:
                        _safe_addstr(self.stdscr, row, max_x - len(tag_s) - 2, tag_s, self.c_accent)

        # Detail panel (only when not in gallery mode)
        if not gallery and detail_top < max_y - 1:
            _safe_addstr(self.stdscr, detail_top, 0, "─" * max(0, max_x - 1), self.c_accent)
            cur = self.current_item()
            if cur is not None:
                avail_h = (max_y - 1) - (detail_top + 1)
                hint = f" [{cur.action_hint()}]"
                head = f" {cur.keys}  —  {cur.title}"
                _safe_addstr(self.stdscr, detail_top + 1, 0, head, self.c_key)
                if len(head) + len(hint) + 2 < max_x:
                    _safe_addstr(self.stdscr, detail_top + 1, max_x - len(hint) - 1, hint, self.c_accent)
                if avail_h >= 2:
                    desc_lines = _wrap_text(cur.desc, max_x - 3, 2 if avail_h >= 4 else 1)
                    for li, dl in enumerate(desc_lines):
                        _safe_addstr(self.stdscr, detail_top + 2 + li, 1, dl, self.c_normal)
                if avail_h >= 3 and cur.note:
                    note_y = max_y - 2
                    _safe_addstr(self.stdscr, note_y, 1, f"Nota: {cur.note}", self.c_accent)
                elif avail_h >= 4 and cur.custom:
                    _safe_addstr(self.stdscr, max_y - 2, 1, "Personalizado (pulsa d para borrar)", self.c_accent)

        # Bottom status / help bar
        bar_y = max_y - 1
        if self.status_msg:
            attr = (self.c_run | curses.A_REVERSE) if self.status_is_err else (self.c_accent | curses.A_REVERSE)
            _safe_addstr(self.stdscr, bar_y, 0, f" {self.status_msg} ".ljust(max_x - 1), attr)
        elif self.searching:
            _safe_addstr(
                self.stdscr,
                bar_y,
                0,
                " Búsqueda activa · Enter: fijar filtro · Esc: limpiar y salir ".ljust(max_x - 1),
                curses.A_REVERSE,
            )
        else:
            help_txt = " ↑↓/jk mover · Tab/←→ cat · / buscar · Enter acción · c copiar · a añadir · d borrar · q salir "
            _safe_addstr(self.stdscr, bar_y, 0, help_txt, self.c_accent)

        self.stdscr.refresh()

    def _prompt_line(self, label: str, initial: str = "") -> Optional[str]:
        """Inline UTF-8 prompt on the bottom bar. Returns None on Esc."""
        buf = list(initial)
        max_y, max_x = self.stdscr.getmaxyx()
        curses.curs_set(1)
        try:
            while True:
                max_y, max_x = self.stdscr.getmaxyx()
                bar_y = max_y - 1
                _safe_addstr(self.stdscr, bar_y, 0, " " * (max_x - 1), curses.A_REVERSE)
                shown_label = f" {label}"
                text = "".join(buf)
                room = max(4, max_x - len(shown_label) - 3)
                if len(text) > room:
                    text = "…" + text[-(room - 1):]
                _safe_addstr(self.stdscr, bar_y, 0, shown_label, curses.A_REVERSE | curses.A_BOLD)
                _safe_addstr(self.stdscr, bar_y, len(shown_label), text, curses.A_REVERSE)
                try:
                    self.stdscr.move(bar_y, min(max_x - 2, len(shown_label) + len(text)))
                except curses.error:
                    pass
                self.stdscr.refresh()

                try:
                    ch = self.stdscr.get_wch()
                except curses.error:
                    continue

                if ch in ("\n", "\r", curses.KEY_ENTER):
                    return "".join(buf).strip()
                if ch == "\x1b":
                    return None
                if ch in ("\x7f", "\b", curses.KEY_BACKSPACE):
                    if buf:
                        buf.pop()
                elif isinstance(ch, str) and ch.isprintable():
                    buf.append(ch)
        finally:
            curses.curs_set(0)

    def _run_shell_background(self, command: str, label: str) -> None:
        try:
            proc = subprocess.run(
                ["/bin/zsh", "-c", command],
                capture_output=True,
                text=True,
                timeout=30,
            )
            if proc.returncode == 0:
                out = (proc.stdout or "").strip().splitlines()
                summary = out[0] if out else f"Listo: {label}"
                self.set_status(f"✓ {summary}")
            else:
                err = (proc.stderr or proc.stdout or "").strip().splitlines()
                summary = err[0] if err else f"código {proc.returncode}"
                self.set_status(f"Error ({label}): {summary}", err=True)
        except (OSError, subprocess.SubprocessError) as exc:
            self.set_status(f"Error ({label}): {exc}", err=True)

    def _run_shell_foreground(self, command: str, pause: bool) -> None:
        curses.def_prog_mode()
        curses.endwin()
        try:
            print(f"\033[2m$ {command}\033[0m\n", flush=True)
            subprocess.run(["/bin/zsh", "-c", command])
            if pause:
                try:
                    input("\nPulsa Enter para volver a Comandos...")
                except (EOFError, KeyboardInterrupt):
                    pass
        except KeyboardInterrupt:
            pass
        finally:
            curses.reset_prog_mode()
            self.stdscr.keypad(True)
            self.stdscr.refresh()
            curses.curs_set(0)

    def _execute_item(self, it: Item) -> None:
        if it.kind == "shortcut":
            ok, msg = _copy_to_clipboard(it.text_to_copy())
            self.set_status(msg, err=not ok)
            return

        if it.kind == "prompt":
            val = self._prompt_line(it.prompt_label or "Valor: ")
            if not val:
                self.set_status("Cancelado.")
                return
            if it.run_cmd == "__MKDIR__":
                try:
                    target = Path(val).expanduser()
                    target.mkdir(parents=True, exist_ok=True)
                    self.set_status(f"✓ Carpeta creada: {target}")
                except OSError as exc:
                    self.set_status(f"Error creando carpeta: {exc}", err=True)
                return
            if it.run_cmd == "__TOUCH__":
                try:
                    target = Path(val).expanduser()
                    target.parent.mkdir(parents=True, exist_ok=True)
                    target.touch(exist_ok=True)
                    self.set_status(f"✓ Archivo creado: {target}")
                except OSError as exc:
                    self.set_status(f"Error creando archivo: {exc}", err=True)
                return
            command = it.run_cmd.replace("{arg}", shlex.quote(val))
            if it.background:
                self._run_shell_background(command, it.title)
            else:
                self._run_shell_foreground(command, pause=it.pause)
            return

        # kind == "cmd"
        if it.background:
            self._run_shell_background(it.run_cmd, it.title)
        else:
            self._run_shell_foreground(it.run_cmd, pause=it.pause)

    def _add_custom_item(self) -> None:
        keys = self._prompt_line("Comando o atajo (ej. docker ps): ")
        if not keys:
            self.set_status("Cancelado.")
            return
        title = self._prompt_line("Descripción corta: ")
        if not title:
            self.set_status("Cancelado.")
            return
        default_cat = CUSTOM_CATEGORY
        cat = self._prompt_line(f"Categoría (Enter = {default_cat}): ", "")
        if cat is None:
            self.set_status("Cancelado.")
            return
        cat = cat.strip() or default_cat
        is_cmd_ans = self._prompt_line("¿Ejecutable en terminal? (s/n, Enter = s): ")
        if is_cmd_ans is None:
            self.set_status("Cancelado.")
            return
        is_cmd = is_cmd_ans.lower() not in ("n", "no")

        new_item = Item(
            category=cat,
            keys=keys,
            title=title,
            desc=title,
            note="Añadido por ti (guardado en ~/.config/comandos/custom.json).",
            kind="cmd" if is_cmd else "shortcut",
            run_cmd=keys if is_cmd else "",
            copy_text=keys,
            pause=is_cmd,
            custom=True,
        )
        self.all_items.append(new_item)
        ok, msg = _save_custom_items(self.all_items)
        self.apply_filter()
        if ok:
            # Select newly added item if visible
            for i, it in enumerate(self.filtered):
                if it is new_item:
                    self.selected = i
                    break
            self.set_status(f"✓ Añadido: {keys}")
        else:
            self.set_status(msg, err=True)

    def _delete_custom_item(self) -> None:
        cur = self.current_item()
        if cur is None:
            return
        if not cur.custom:
            self.set_status("Solo puedes borrar comandos personalizados (añadidos con 'a').", err=True)
            return
        ans = self._prompt_line(f"¿Borrar '{cur.keys}'? (s/n): ")
        if not ans or ans.lower() not in ("s", "si", "sí", "y", "yes"):
            self.set_status("Cancelado.")
            return
        self.all_items = [it for it in self.all_items if it is not cur]
        ok, msg = _save_custom_items(self.all_items)
        self.apply_filter()
        self.set_status(f"✓ Eliminado: {cur.keys}" if ok else msg, err=not ok)

    def run(self) -> None:
        while True:
            self.render()
            try:
                ch = self.stdscr.get_wch()
            except curses.error:
                continue
            except KeyboardInterrupt:
                break

            if ch == curses.KEY_RESIZE:
                continue

            self.status_msg = ""
            self.status_is_err = False

            if self.searching:
                if ch == "\x1b":
                    self.searching = False
                    self.query = ""
                    self.apply_filter()
                elif ch in ("\n", "\r", curses.KEY_ENTER):
                    self.searching = False
                elif ch in ("\x7f", "\b", curses.KEY_BACKSPACE):
                    self.query = self.query[:-1]
                    self.selected = 0
                    self.apply_filter()
                elif ch == curses.KEY_DOWN:
                    self.selected = min(max(0, len(self.filtered) - 1), self.selected + 1)
                elif ch == curses.KEY_UP:
                    self.selected = max(0, self.selected - 1)
                elif isinstance(ch, str) and ch.isprintable():
                    self.query += ch
                    self.selected = 0
                    self.apply_filter()
                continue

            # Normal navigation mode
            cats = self.categories()
            max_y, max_x = self.stdscr.getmaxyx()
            _, list_height, _ = self._list_bounds(max_y, gallery=self._is_gallery_mode(max_x))

            if ch in ("q", "Q", "\x1b"):
                break
            elif ch in ("/",):
                self.searching = True
            elif ch in ("j", curses.KEY_DOWN):
                if self.filtered:
                    self.selected = min(len(self.filtered) - 1, self.selected + 1)
            elif ch in ("k", curses.KEY_UP):
                if self.filtered:
                    self.selected = max(0, self.selected - 1)
            elif ch in ("g", curses.KEY_HOME):
                self.selected = 0
            elif ch in ("G", curses.KEY_END):
                self.selected = max(0, len(self.filtered) - 1)
            elif ch == curses.KEY_NPAGE:
                self.selected = min(max(0, len(self.filtered) - 1), self.selected + list_height)
            elif ch == curses.KEY_PPAGE:
                self.selected = max(0, self.selected - list_height)
            elif ch in ("\t", "l", curses.KEY_RIGHT):
                self.cat_index = (self.cat_index + 1) % len(cats)
                self.selected = 0
                self.apply_filter()
            elif ch in ("h", curses.KEY_LEFT, curses.KEY_BTAB):
                self.cat_index = (self.cat_index - 1) % len(cats)
                self.selected = 0
                self.apply_filter()
            elif isinstance(ch, str) and ch.isdigit():
                idx = int(ch)
                if 0 <= idx < len(cats):
                    self.cat_index = idx
                    self.selected = 0
                    self.apply_filter()
            elif ch in ("c", "y"):
                cur = self.current_item()
                if cur:
                    ok, msg = _copy_to_clipboard(cur.text_to_copy())
                    self.set_status(msg, err=not ok)
            elif ch in ("\n", "\r", curses.KEY_ENTER):
                cur = self.current_item()
                if cur:
                    self._execute_item(cur)
            elif ch == "a":
                self._add_custom_item()
            elif ch == "d":
                self._delete_custom_item()


def _print_list(query: str = "") -> None:
    items = _build_catalog()
    q_norm = _normalize(query.strip())
    if q_norm:
        tokens = q_norm.split()
        items = [
            it
            for it in items
            if all(
                tok in _normalize(" ".join([it.keys, it.title, it.desc, it.note, it.category, it.run_cmd]))
                for tok in tokens
            )
        ]

    if not items:
        print(f"No se encontraron comandos para: {query!r}")
        return

    grouped: dict[str, List[Item]] = {}
    for it in items:
        grouped.setdefault(it.category, []).append(it)

    for cat, entries in grouped.items():
        print(f"\n── {cat} ──")
        for it in entries:
            marker = "▶" if it.kind in ("cmd", "prompt") else "·"
            print(f"  {marker} {it.keys:<28} {it.title}")
            if it.note:
                print(f"      Nota: {it.note}")
    print()


def _print_help() -> None:
    print(
        """Uso: comandos [opciones] [búsqueda]

Panel interactivo de comandos y atajos diarios adaptado a tu Mac
(AeroSpace, Kitty, Zsh, Sequoia scripts, Neovim/Kandly y teclado Latin American).

Opciones:
  -l, --list [búsqueda]  Imprime la lista por categoría y sale
  -h, --help             Muestra esta ayuda

Atajos dentro del programa:
  ↑/↓ o j/k              Mover selección
  Tab / ←/→ / 0..8       Cambiar categoría
  /                      Buscar en vivo (ignora acentos)
  Enter                  Ejecutar comando o copiar atajo
  c                      Copiar al portapapeles (pbcopy)
  a                      Añadir comando personalizado
  d                      Borrar comando personalizado
  q / Esc                Salir"""
    )


def main(argv: List[str]) -> int:
    _setup_env()

    if len(argv) >= 2 and argv[1] in ("-h", "--help"):
        _print_help()
        return 0

    if len(argv) >= 2 and argv[1] in ("-l", "--list"):
        _print_list(" ".join(argv[2:]))
        return 0

    initial_query = " ".join(argv[1:]) if len(argv) >= 2 else ""

    if not sys.stdin.isatty() or not sys.stdout.isatty():
        _print_list(initial_query)
        return 0

    try:
        curses.wrapper(lambda stdscr: App(stdscr, initial_query=initial_query).run())
    except KeyboardInterrupt:
        pass
    return 0


if __name__ == "__main__":
    raise SystemExit(main(sys.argv))
