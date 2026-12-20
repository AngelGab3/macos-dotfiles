# Dotfiles macOS | AeroSpace + SketchyBar + Pywal16

Adaptación modular para macOS (Apple Silicon) inspirada en [RoshTzsche/dotfiles](https://github.com/RoshTzsche/dotfiles), gestionada con **GNU Stow**.

## Stack

| Componente | Linux (Referencia) | macOS (Este repo) |
| :--- | :--- | :--- |
| **Tiling WM** | Hyprland | **AeroSpace** (sin desactivar SIP) |
| **Bordes** | Hyprland borders | **JankyBorders** (`borders`) |
| **Barra superior** | Waybar + Pomodoro | **SketchyBar** + `pomodoro.py` |
| **Colores dinámicos** | Pywal | **Pywal16** (`wal`) |
| **Terminal** | Kitty | **Kitty** |
| **Launcher** | Rofi / Wofi | **Raycast** |
| **Editor / Notas / PDF** | Neovim + Obsidian + Typst + Zathura | **LazyVim** + `pywal.nvim` + `obsidian.nvim` + `tinymist` + **Skim** |
| **Monitor & Info** | `btop` + `fastfetch` | **`btop`** (tema Pywal) + **`fastfetch`** |
| **Shell** | Fish | **Zsh** (respetando Powerlevel10k / Oh My Zsh) |
| **Modo lectura** | Shader GLSL E-Ink | Escala de grises nativa vía CoreGraphics (`CGDisplayForceToGray`) |

## Despliegue con GNU Stow

```bash
cd /Users/vero/Documents/Linux
stow -v -t ~ aerospace borders sketchybar kitty wal fastfetch scripts zsh nvim
```

Para aplicar el wallpaper y generar la paleta Pywal inicial:

```bash
~/Scripts/set_wallpaper.sh
brew services restart sketchybar
brew services restart borders
open -a AeroSpace
```

## Atajos principales

| Atajo | Acción |
| :--- | :--- |
| `Alt + Q` | Abrir Kitty |
| `Alt + E` | Abrir Finder en `~` |
| `Alt + W` | Siguiente wallpaper + regenerar colores Pywal en todo el sistema |
| `Alt + D` | Activar / desactivar Modo Lectura (escala de grises) |
| `Alt + F` | Pantalla completa |
| `Alt + Space` | Alternar ventana flotante / tiling |
| `Alt + H/J/K/L` | Mover foco (estilo Vim) |
| `Alt + Shift + H/J/K/L` | Mover ventana |
| `Alt + 1..9 / 0` | Cambiar de workspace (`一` .. `十`) |
| `Alt + Shift + 1..9 / 0` | Enviar ventana al workspace |
| `Alt + R` | Modo redimensionar (`h/j/k/l`, `Enter`/`Esc` para salir) |
| `Alt + Shift + C` | Recargar AeroSpace |
| `Leader + t` (en `.typ`) | Abrir PDF compilado con Skim (o Sioyek si está instalado) |
| `:WalReload` (en Neovim) | Recargar tema Pywal |

## Wallpapers

Agrega imágenes `.png`, `.jpg` o `.jpeg` en `~/Pictures/wallpapers/`. Cada vez que ejecutes `Alt + W` o `walnext`, rotará al siguiente wallpaper y actualizará:
- Fondo de todos los escritorios/monitores
- Kitty (`SIGUSR1`)
- SketchyBar
- JankyBorders
- Neovim (`SIGUSR1`)
- Tema de `btop` (`~/.config/btop/themes/pywal.theme`)

## Configuración única recomendada en macOS

1. **Permisos de Accesibilidad**: en *Ajustes del Sistema → Privacidad y seguridad → Accesibilidad*, habilita **AeroSpace**.
2. **Ocultar barra nativa**: en *Ajustes del Sistema → Centro de control → Ocultar y mostrar automáticamente la barra de menú → Siempre*, para que SketchyBar quede limpio arriba.
3. **Raycast**: abre Raycast una vez para completar la configuración inicial (y opcionalmente asigna `Cmd + Space` desactivando el atajo de Spotlight).
4. **Notas Obsidian**: la bóveda por defecto apunta a `~/Notes` (con subcarpetas `diario/` y `templates/`).
