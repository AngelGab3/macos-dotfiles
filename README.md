# Dotfiles | macOS + AeroSpace

<div align="center">
  <img src="assets/desktop-system.jpg" alt="Sequoia Desktop & Liquid Glass Dock" width="100%">
  <br><br>
  <p>
    <img src="https://img.shields.io/badge/macOS-Apple%20Silicon-111111?style=flat-square&logo=apple&logoColor=white" alt="macOS Apple Silicon">
    <img src="https://img.shields.io/badge/WM-AeroSpace-282930?style=flat-square" alt="AeroSpace">
    <img src="https://img.shields.io/badge/Suite-Rust%20Native-1c6b94?style=flat-square&logo=rust&logoColor=white" alt="Rust Suite">
    <img src="https://img.shields.io/badge/Theme-Pywal16-454752?style=flat-square" alt="Pywal16">
    <img src="https://img.shields.io/badge/Widgets-%C3%9Cbersicht-8a2d78?style=flat-square" alt="Übersicht">
  </p>
  <p><i>"Minimalismo funcional, precisión en teclado y estética adaptativa en macOS."</i></p>
</div>

## Filosofía y Entorno

Configuración modular de macOS orientada al uso intensivo del teclado y gestionada con **GNU Stow**. Diseñada para mantener un flujo de trabajo limpio, sin distracciones, con rendimiento nativo (sin desactivar SIP) y una estética unificada **Sequoia Monochrome Light** sincronizada vía **Pywal16**.

* **Arquitectura:** Apple Silicon (macOS)
* **Window Manager:** AeroSpace (tiling automático, sin desactivar SIP)
* **Bordes:** JankyBorders (`borders`, estilo redondeado sincronizado con Pywal16)
* **Colores:** Pywal16 (paleta *Sequoia Monochrome Light* por defecto o extracción dinámica con `--dynamic`)
* **Tipografía:** JetBrainsMono Nerd Font (terminal y editor) · SF Pro (widgets de escritorio)
* **Gestión:** GNU Stow (paquetes modulares con symlinks hacia `~`)

---

## Tech Stack

| Componente | Herramienta | Detalles |
| :--- | :--- | :--- |
| **Tiling WM** | **AeroSpace** | Layout `tiles` automático, 10 workspaces, modo resize y gaps mínimos (`6px` / `8px`) |
| **Bordes** | **JankyBorders** | Bordes redondeados (`3.0px`, HiDPI) actualizados en vivo desde Pywal16 |
| **Colores dinámicos** | **Pywal16** (`wal`) | Paleta *Sequoia Monochrome Light* o generación dinámica desde el wallpaper |
| **Terminal** | **Kitty** | Acelerada por GPU, transparencia (`0.88`) + blur (`24`), control remoto y recarga vía `SIGUSR1` |
| **Shell** | **Zsh** | Powerlevel10k, `zoxide`, `fzf`, `zsh-autosuggestions`, `zsh-syntax-highlighting` |
| **Launcher** | **Raycast** | Lanzador rápido de aplicaciones y comandos |
| **Editor** | **Neovim (LazyVim)** | `pywal.nvim`, `obsidian.nvim`, `tinymist`, `typst-preview.nvim` y puente `kandly` |
| **Escritura & PDF** | **Obsidian + Typst + Skim** | Notas Markdown/Zettelkasten, compilación automática al guardar en `.typ` y vista en Skim / Sioyek |
| **Widgets de escritorio** | **Übersicht** | `sequoia-dock`, `youtube-orb`, `math-clock`, `quick-folders`, `flashcards` y `whatsapp` |
| **Suite nativa en Rust** | **Workspace `rust/`** | `sequoia-dj`, `sequoia-yt`, `sequoia-finder`, `sequoia-comandos`, `sequoia-ada`, `sequoia-live`, `sequoia-notebook`, `sequoia-pomo`, `sequoia-lock` y `sequoia-fetch` |
| **Monitorización** | **`btop` + `fastfetch`** | Monitor de sistema con tema Pywal y resumen visual con logo `kitty-direct` |
| **Git & GitHub** | **`lazygit` + `gh` + `delta`** | Flujo Git en terminal (`lg`) con diffs mejorados |
| **Asistente CLI** | **Antigravity CLI** (`agy`) | Sesiones interactivas (`agy`/`ag`/`ai`), consultas rápidas (`ask`) y revisión de diffs (`gdiff`) |
| **Modo Lectura** | **CoreGraphics / UniversalAccess** | Escala de grises nativa sin sobrecarga gráfica (`toggle_reading_mode.sh`) |

---

## Características Principales

### Motor de Wallpapers y Paleta Unificada (`set_wallpaper.sh`)
* Rota imágenes (`.png`, `.jpg`, `.jpeg`) ubicadas en `~/Pictures/wallpapers/` guardando el estado en `~/.last_wallpaper`.
* Aplica por defecto el esquema bloqueado **Sequoia Monochrome Light** (`wal/.config/wal/colorschemes/light/sequoia-monochrome-light.json`) o extrae una paleta clara dinámica a partir del fondo ejecutando `~/Scripts/set_wallpaper.sh --dynamic`.
* Propaga los cambios al instante en todos los escritorios y monitores, **Kitty** (`SIGUSR1`), **JankyBorders**, **Neovim** (`SIGUSR1`), **`btop`** (`~/.config/btop/themes/pywal.theme`) y **Übersicht**.

### Dock *Liquid Glass* y Widgets de Escritorio (Übersicht)
* **`sequoia-dock.widget`** — dock flotante en la parte inferior central sincronizado con `~/.cache/wal/colors-ubersicht.json`; al pasar el cursor sobre cada módulo se despliega su tarjeta hacia arriba:
  * **Enfoque:** temporizador Pomodoro interactivo (`pomodoro.py`), reloj, **Modo Lock** de redes sociales en Chrome (`social_lock.py`, vinculado al Pomodoro o manual), interruptor de Modo Lectura y acceso rápido a `agy`.
  * **Agenda:** próximos eventos de macOS Calendar / Notion Calendar y tareas pendientes de `~/Notes/diario/`.
  * **Geometry:** seguimiento de `Geometry_and_Physics` (progreso de sesiones `.tex`/`.pdf`, último commit, acceso directo al Roadmap en Neovim y LazyGit).
  * **Kandly:** estado del worker local (`127.0.0.1:8765`), tarjetas FSRS pendientes, estado del puente iPad/Bonjour (`_kandly._tcp`), últimos cuadernos (abrir `.md` en Neovim o `.pdf` en Skim), recorte `Snip` y liberación de RAM de modelos locales.
  * **GitHub:** heatmap de contribuciones de 14 semanas (`@AngelGab3`) y lista de hasta 6 repos locales clicables directo hacia LazyGit.
  * **Audio:** gestión de equipos Bluetooth de audio (batería en vivo vía `pmset`, conectar/desconectar vía `blueutil`, cambio de salida vía `SwitchAudioSource`, bloqueo de micrófono interno MacBook), **Encontrar auriculares** (`Izq`/`Der`/`Ambos`) y **Ecualizador global de 8 bandas** (`64..8k Hz` + 6 presets) vía motor Swift CoreAudio/`AVAudioUnitEQ` sobre `BlackHole 2ch`.
  * **Sistema:** IP local (clic para copiar), velocidad de internet en vivo + speedtest (`networkQuality`), dispositivos USB-MIDI (CoreMIDI + botón **Piano**), puertos Serial (ESP32/Arduino), gráficas SVG en vivo de CPU/RAM, barra de espacio en disco y herramientas activas.
* **`quick-folders.widget`** — panel en la esquina superior derecha con las 5 carpetas más usadas combinando `zoxide` y carpetas recientes de `~/Documents` y `~/Notes` (clic para abrir en Finder, botón `>_` al hover para abrir en Kitty).
* **`youtube-orb.widget`** — visualizador *Liquid Glass* en la esquina superior izquierda conectado al daemon nativo en Rust **`sequoia-yt`** (`127.0.0.1:8767`): audio de YouTube sin video ni anuncios (`Opus 48 kHz Hi-Fi` / `Turbo`), radio en vivo, cola persistente, biblioteca `~/Music` y descargas M4A. Incluye **3 estilos visuales seleccionables** desde el encabezado o clic derecho (`Nation` estilo *Chill Nation* de 7 capas arcoíris, `Corona` espectral radial de 48 barras con *peak-hold* y ondas expansivas, y `Orbe` líquido monocromo), expansión dinámica con detector de *beats*, botón **`DJ`** para abrir `sequoia-dj` y puente UDP FFT (`127.0.0.1:8768`).
* **`flashcards.widget`** — panel compacto en el lado derecho para repaso diario de flashcards FSRS sincronizadas con Kandly.
* **`whatsapp.widget`** — burbujas flotantes minimalistas en la esquina inferior derecha para chats recientes y mensajes sin leer.
* **`math-clock.widget`** — wallpaper minimalista centrado en negro y blanco (`z-index: 0`) con reloj analógico matemático en `STIXGeneral`, marca de agua de átomo de Bohr, 12 expresiones matemáticas reales (fracciones, integrales, sumatorias, productorias, determinantes y binomiales) y agujas finas en vivo.

### Mezcladora DJ en Terminal (`sequoia-dj`)
* **2 decks independientes (`A` / `B`)** escritos en Rust con audio nativo de baja latencia (`CoreAudio` vía `cpal`) y decodificación `ffmpeg` a PCM estéreo `48 kHz`.
* Carga pistas locales de **`~/Music`**, búsquedas de **YouTube** o la **cola de `sequoia-yt`**, reutilizando descargas y caché local (`~/.cache/sequoia-widgets/yt-audio-cache`).
* **DSP en tiempo real:** EQ de 3 bandas biquad (Low/Mid/High + *kills* `-42 dB`), filtro bipolar LP/HP, crossfader *equal-power* y *soft limiter*.
* **Herramientas DJ:** detección automática de **BPM** (`70–175 BPM`) + *first beat*, **Sync** inteligente (incluye medio/doble tiempo), *waveforms* de 3 bandas con desplazamiento y *beat grid*, 4 **Hot Cues**, **Auto-Loop** (`1/2/4/8` beats), *beat jump*, *pitch bend* y *Tap Tempo*.
* **Preescucha y MIDI:** salida para audífonos (`Off` / `Split L/R` / `Dual Device` configurable en caliente con `O`) y soporte **`CoreMIDI`** con **MIDI Learn** persistente (`M`).
* **Interfaz híbrida mouse + teclado:** todos los botones, sliders, barra *overview* y crossfader son cliqueables/arrastrables, con rueda para scroll y paleta **TrueColor adaptativa** sincronizada con Pywal16 (`sequoia-monochrome-light` y tema oscuro).
* **Sincronización en vivo:** envía el espectro FFT del *master* a 30 Hz por UDP (`127.0.0.1:8768`) para que `youtube-orb.widget` reaccione a tu mezcla en tiempo real.

### Modo Lectura Nativo (Blanco y Negro)
* `~/Scripts/toggle_reading_mode.sh` activa o desactiva el filtro de escala de grises a nivel de sistema mediante `MediaAccessibility`, `UniversalAccess` y `CoreGraphics`.
* Admite los argumentos `toggle`, `on`, `off` y `status`, e incluye notificaciones nativas de macOS.

### Flujo Académico: Typst, Obsidian y Puente iPad (Kandly)
* **Typst + Neovim:** `tinymist` compila automáticamente el PDF al guardar y `<leader>t` abre la vista previa en **Sioyek** o **Skim** (con soporte de `typst-preview.nvim`).
* **Obsidian (`obsidian.nvim`):** dos bóvedas configuradas (`personal` en `~/Notes` con notas diarias en `diario/` y `templates/`, y `kandly` en `~/Documents/My_notes/vault`), con `<leader>kp` para abrir el PDF hermano en Skim.
* **Puente Apple Pencil en vivo (`kandly.lua`):** inserta trazos capturados desde el iPad directamente en la posición del cursor de Neovim en formato **LaTeX** (`<leader>kl`), **TikZ** (`<leader>kt`) o **SVG** (`<leader>ks`), complementado con recortes OCR (`Alt + M`) y dictado (`Alt + Shift + M`).
* **Google Colab en Neovim + Kitty (`colab.lua`):** `jupytext.nvim`, `molten-nvim`, `image.nvim` (backend Kitty) y `colab.nvim` con venv aislado (`~/.local/share/nvim/colab-venv`). Comandos: `:ColabLogin`, `<leader>mn` / `<leader>mg` (T4) / `<leader>mL` (L4), `<leader>ms` (stop), `<leader>mi`/`<leader>mc` (Molten).
* **Sequoia Finder (`sequoia-finder`) — sección `ESPACIOS`:** barra lateral izquierda con **Kandly** (bóveda local), **Drive** (vía `rclone lsjson`, 0 RAM fija, clic abre en navegador o Google Colab para `.ipynb`), **NotebookLM** (`sequoia-notebook` directo y acción "Enviar a NotebookLM") y **Python** (gestor unificado de entornos `uv`/`.venv`/`conda`).

### Gestión de Tiempo (Pomodoro)
* Script autónomo en Python (`~/Scripts/pomodoro.py`) con ciclos de 25 / 5 / 15 minutos (descanso largo cada 4 ciclos) y notificaciones nativas de macOS.
* Controlable desde terminal (`pomo status|toggle|skip|reset`) o directamente desde el módulo **Enfoque** del dock.

### Asistente y Flujo de Terminal (Zsh + Antigravity CLI)
* Prompt **Powerlevel10k** ajustado a fondo claro (`#edeef2`), resaltado de sintaxis y autosugerencias en tonos pizarra de alto contraste.
* Integración directa con **`zoxide`**, **`fzf`** y helpers listos para IA en terminal (`agy`, `ask`, `gdiff`).

## Galería

<table align="center">
  <tr>
    <td width="50%" align="center">
      <img src="assets/desktop-system.jpg" alt="Escritorio, Math Clock y Dock Liquid Glass" width="100%">
      <br>
      <sub><b>Escritorio, Math Clock y Dock Liquid Glass</b> — Monitor de sistema con molécula de cafeína, CPU/RAM, carpetas rápidas y flashcards</sub>
    </td>
    <td width="50%" align="center">
      <img src="assets/desktop-music.jpg" alt="YouTube Audio y visualizador reactivo" width="100%">
      <br>
      <sub><b>YouTube Audio & Visualizador reactivo</b> — Estilo <code>Nation</code> (con alternancia a <code>Corona</code> y <code>Orbe</code>), panel de música y botón <code>DJ</code></sub>
    </td>
  </tr>
  <tr>
    <td width="50%" align="center">
      <img src="assets/sequoia-dj.jpg" alt="Sequoia DJ en terminal" width="100%">
      <br>
      <sub><b>Sequoia DJ</b> — Mezcladora TUI en Rust con 2 decks, EQ 3 bandas, BPM Sync, biblioteca <code>~/Music</code> + YouTube y soporte mouse/MIDI</sub>
    </td>
    <td width="50%" align="center">
      <img src="assets/sequoia-finder.jpg" alt="Sequoia Finder en terminal" width="100%">
      <br>
      <sub><b>Sequoia Finder</b> — Explorador TUI con vista de tarjetas, estado Git en vivo y sección de <i>Espacios</i> (Kandly, Drive, NotebookLM, Python)</sub>
    </td>
  </tr>
</table>

---

## Instalación

Este repositorio utiliza **GNU Stow** para crear enlaces simbólicos limpios hacia `~`.

### 1. Clonar el repositorio

```bash
git clone https://github.com/AngelGab3/macos-dotfiles.git ~/macos-dotfiles
cd ~/macos-dotfiles
```

### 2. Instalar dependencias (Homebrew)

```bash
# Herramientas CLI y bordes
brew install stow neovim fastfetch btop lazygit gh git-delta zoxide fzf \
  zsh-autosuggestions zsh-syntax-highlighting felixkratz/formulae/borders

# Pywal16
uv tool install pywal16   # o: pipx install pywal16

# Aplicaciones y fuente
brew install --cask nikitabobko/tap/aerospace kitty raycast skim uebersicht \
  font-jetbrains-mono-nerd-font
```

### 3. Desplegar configuraciones con GNU Stow

```bash
stow -v -t ~ aerospace borders kitty wal fastfetch scripts zsh nvim lazygit ubersicht
```

### 4. Compilar la suite nativa en Rust (opcional si no usas los binarios incluidos)

```bash
./rust/build.sh
```

### 5. Aplicar tema inicial y arrancar servicios

```bash
# Agrega imágenes (.png, .jpg o .jpeg) en ~/Pictures/wallpapers/
~/Scripts/set_wallpaper.sh
brew services restart borders
open -a AeroSpace
```

### 6. Configuración única en macOS

1. **Accesibilidad:** en *Ajustes del Sistema → Privacidad y seguridad → Accesibilidad*, habilita **AeroSpace**.
2. **Raycast:** abre Raycast una vez para completar la configuración inicial (opcionalmente asigna `Cmd + Space` desactivando el atajo de Spotlight).
3. **Obsidian:** crea o apunta las bóvedas `~/Notes` (con subcarpetas `diario/` y `templates/`) y `~/Documents/My_notes/vault`.
4. **Calendario / Notion (opcional):** la primera ejecución de los widgets genera `~/.config/sequoia-widgets/config.json`. Por defecto lee los calendarios sincronizados en macOS Calendar; para añadir feeds `.ics` privados de Notion Calendar o consultar una base de datos directamente, configura:
   * `ics_urls`: lista de URLs `.ics`
   * `notion_token` y `notion_database_id`: credenciales de una integración de Notion (opcional)

---

## Atajos de Teclado y Comandos

### AeroSpace (Sistema y Ventanas)

| Atajo | Acción |
| :--- | :--- |
| `Alt + Enter` | Abrir nueva ventana de Kitty |
| `Alt + E` | Abrir Finder en `~` |
| `Alt + A` | Abrir el panel interactivo de comandos y atajos (`comandos.py`) en Kitty flotante |
| `Alt + W` | Rotar wallpaper y recargar colores Pywal16 en todo el sistema |
| `Alt + D` | Activar / desactivar Modo Lectura (escala de grises) |
| `Alt + G` | Abrir Kitty con Antigravity CLI (`agy`) |
| `Alt + N` | Abrir la TUI nativa de **NotebookLM** (`sequoia-notebook`) |
| `Alt + M` | Recorte de ecuación offline (`kandly-snip`) |
| `Alt + Shift + M` | Dictado rápido (`kandly-dictate`) |
| `Alt + Y` | Buscar y elegir audio de YouTube (top 3, sin video ni anuncios) |
| `Alt + Shift + Y` | Pausar / reanudar reproducción de YouTube Audio |
| `Alt + B` | Activar / desactivar Modo Lock de redes sociales en Chrome |
| `Alt + F` | Pantalla completa |
| `Alt + Space` | Alternar ventana flotante / tiling |
| `Alt + /` | Alternar orientación de tiles (horizontal / vertical) |
| `Alt + ,` | Alternar layout acordeón (horizontal / vertical) |
| `Alt + H / J / K / L` | Mover foco entre ventanas (estilo Vim) |
| `Alt + Shift + H / J / K / L` | Mover ventana activa |
| `Alt + 1..9 / 0` | Cambiar al workspace `1..10` |
| `Alt + Shift + 1..9 / 0` | Mover ventana activa al workspace `1..10` |
| `Alt + R` | Entrar en modo redimensionar (`h/j/k/l`, `Enter` o `Esc` para salir) |
| `Alt + Shift + C` | Recargar configuración de AeroSpace |

### Neovim (Escritura, Notas y Kandly)

| Atajo / Comando | Acción |
| :--- | :--- |
| `<leader>t` (en `.typ`) | Abrir PDF compilado con Sioyek o Skim |
| `<leader>kp` (en `.md`) | Abrir PDF hermano de la nota en Skim |
| `<leader>ch` (en `.md`) | Marcar / desmarcar checkbox en Obsidian |
| `<leader>kl` | Capturar ecuación **LaTeX** desde iPad (`:KandlyLatex`) |
| `<leader>kt` | Capturar diagrama **TikZ** desde iPad (`:KandlyTikz`) |
| `<leader>ks` | Capturar trazo **SVG** desde iPad (`:KandlySvg`) |
| `:WalReload` | Recargar paleta Pywal16 manualmente |

### Aliases y Helpers de Zsh

| Comando | Descripción |
| :--- | :--- |
| `walnext` | Ejecuta `~/Scripts/set_wallpaper.sh` (admite `--dynamic` o `--current`) |
| `readmode` | Controla el Modo Lectura (`toggle`, `on`, `off`, `status`) |
| `pomo` | Controla el Pomodoro (`status`, `toggle`, `skip`, `reset`) |
| `lg` | Abre `lazygit` con el tema configurado |
| `agy` / `ag` / `ai` | Inicia una sesión interactiva de Antigravity CLI |
| `nb` / `notebook` | Abre la TUI nativa de **NotebookLM** (`sequoia-notebook`) |
| `ask "<pregunta>"` | Consulta rápida no interactiva (`agy -p`) |
| `gdiff` | Revisa el `git diff` actual (o staged) en español con `agy` |
| `piano` | Lanza `piano-studio` vía `uv` |
| `comandos` / `atajos` / `ayuda` | Abre el programa interactivo de comandos y atajos diarios (`~/Scripts/comandos.py`) |
| `desktop-hide` / `desktop-show` | Oculta o muestra los iconos del escritorio en Finder |

---

## Estructura del Repositorio

```text
.
├── aerospace/   # Configuración de AeroSpace y atajos de teclado
├── assets/      # Capturas de pantalla y recursos del README
├── borders/     # Configuración de JankyBorders (bordersrc)
├── fastfetch/   # Diseño de fastfetch con logo kitty-direct
├── kitty/       # Configuración y tema activo de Kitty
├── lazygit/     # Tema y preferencias de LazyGit
├── nvim/        # Plugins de LazyVim (pywal, obsidian, typst, kandly, colab)
├── rust/        # Workspace Rust (sequoia-dj, sequoia-yt, finder, notebook, etc.)
├── scripts/     # Scripts de wallpaper, modo lectura, Pomodoro, widgets y bin/
├── ubersicht/   # Widgets sequoia-dock, youtube-orb, math-clock, quick-folders, flashcards y whatsapp
├── wal/         # Esquema Sequoia Monochrome Light y plantillas Pywal16
└── zsh/         # Integración de tema, aliases y helpers de terminal
```

---

<div align="center">
  <i>by AngelGab3.</i>
</div>
