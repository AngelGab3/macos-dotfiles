---
name: sequoia-macos
description: >-
  Operates the user's macOS Sequoia dotfiles environment (AeroSpace tiling WM,
  Pomodoro timer, Chrome Social Lock, grayscale Reading Mode, Pywal16 wallpapers,
  YouTube Audio daemon on :8767, Audio/Bluetooth/EQ/Find Buds, Kandly local worker
  on :8765, Obsidian vaults in ~/Notes and ~/Documents/My_notes/vault,
  Geometry_and_Physics, and Wi-Fi printing (Brother DCP-T310 via Aspire). Use
  whenever the user asks Ada or Antigravity to control their Mac, focus tools,
  audio, music, wallpapers, daily notes, printing, or Sequoia widgets.
---

# Sequoia macOS Ecosystem Control

Use these exact commands on this machine (Apple Silicon macOS Sequoia, dotfiles in `~/Documents/Linux`, symlinked at `~/Scripts`).

After changing widget-visible state (Pomodoro, Social Lock, Reading Mode, Audio, Kandly), refresh Übersicht:
```bash
osascript -e 'tell application id "tracesOf.Uebersicht" to refresh' >/dev/null 2>&1 || true
```

## 1. Focus & Display

- **Pomodoro** (`~/Scripts/bin/sequoia-pomo` / `~/Scripts/widgets/actions.sh`):
  - Status: `~/Scripts/bin/sequoia-pomo status`
  - Toggle start/pause: `~/Scripts/widgets/actions.sh pomo-toggle`
  - Skip phase: `~/Scripts/widgets/actions.sh pomo-skip`
  - Reset: `~/Scripts/widgets/actions.sh pomo-reset`
- **Social Lock (Chrome blocker)** (`~/Scripts/bin/sequoia-lock`):
  - Status (JSON): `~/Scripts/bin/sequoia-lock status`
  - Toggle: `~/Scripts/widgets/actions.sh lock-toggle`
  - Explicit on/off: `~/Scripts/bin/sequoia-lock on` or `~/Scripts/bin/sequoia-lock off`
  - Link with Pomodoro: `~/Scripts/widgets/actions.sh lock-link-toggle`
- **Reading Mode (System Grayscale)** (`~/Scripts/toggle_reading_mode.sh`):
  - Status (`ON`/`OFF`): `/bin/bash ~/Scripts/toggle_reading_mode.sh status`
  - Enable/Disable/Toggle: `/bin/bash ~/Scripts/toggle_reading_mode.sh on|off|toggle`
- **Wallpaper & Pywal16**:
  - Next wallpaper (Sequoia Monochrome Light): `~/Scripts/set_wallpaper.sh`
  - Dynamic palette from wallpaper: `~/Scripts/set_wallpaper.sh --dynamic`

## 2. Music (YouTube Audio Daemon — `127.0.0.1:8767`)

- Ensure daemon running: `~/Scripts/widgets/actions.sh yt-ensure`
- Play/Pause toggle: `~/Scripts/widgets/actions.sh yt-toggle`
- Stop: `~/Scripts/widgets/actions.sh yt-stop`
- Next / Previous track: `~/Scripts/widgets/actions.sh yt-next` / `~/Scripts/widgets/actions.sh yt-prev`
- Open Spotlight music picker: `~/Scripts/widgets/actions.sh yt-search-pick`
- Programmatic search & play:
  1. `POST http://127.0.0.1:8767/api/search` with `{"query": "<song or URL>"}`
  2. If response has `mode == "results"` and non-empty `results`, `POST http://127.0.0.1:8767/api/play` with the selected item (`id`, `url`, `title`, `channel`, `duration`).

## 3. System Volume, Audio, Bluetooth & EQ

- **System Volume**:
  - Read: `osascript -e 'output volume of (get volume settings)'`
  - Set (0–100): `osascript -e 'set volume output volume 50'`
  - Mute/Unmute: `osascript -e 'set volume with output muted'` / `osascript -e 'set volume without output muted'`
- **Audio & EQ (`~/Scripts/widgets/actions.sh`)**:
  - Toggle MacBook mic lock: `~/Scripts/widgets/actions.sh audio-toggle-mic`
  - Toggle global 8-band EQ (`SequoiaEQ.app` + BlackHole 2ch): `~/Scripts/widgets/actions.sh audio-eq-toggle`
  - Apply EQ preset (`Standard`, `Bass Boost`, `Vocal`, `Acoustic`, `Studio`, `Night`): `~/Scripts/widgets/actions.sh audio-eq-preset "<Preset>"`
  - Set output device: `~/Scripts/widgets/actions.sh audio-set-output "<Device Name>"`
  - Connect/Disconnect Bluetooth: `~/Scripts/widgets/actions.sh audio-bt-connect "<MAC>" "<Name>"` / `audio-bt-disconnect "<MAC>"`
  - Find earbuds sound (`both`, `left`, `right`, `stop`): `~/Scripts/widgets/actions.sh audio-find-buds both`

## 4. Notes, Obsidian, Kandly & Projects

- **Personal Obsidian Vault**: `~/Notes`
  - Daily note path: `~/Notes/diario/YYYY-MM-DD.md`
  - Open today's daily note in Kitty/Neovim: `~/Scripts/widgets/actions.sh open-daily-note`
  - To add a quick task or note when asked by voice, append cleanly under `## Tareas` (`- [ ] ...`) or `## Notas rápidas` (`- ...`) in today's daily note (creating it from the standard template if missing).
- **Kandly Vault & Worker (`127.0.0.1:8765`)**:
  - Vault: `~/Documents/My_notes/vault`
  - Open web UI: `~/Scripts/widgets/actions.sh kandly-open-web`
  - Unload local ML models to free RAM (important on 8 GB M1): `~/Scripts/widgets/actions.sh kandly-unload-models`
  - Start worker: `~/Scripts/widgets/actions.sh kandly-start-server`
  - Equation snip: `~/Scripts/widgets/actions.sh kandly-snip`
- **Geometry & Physics**: `~/Documents/Geometry_and_Physics` (or trailing space variant; `~/Scripts/widgets/actions.sh open-geometry-nvim`)
- **NotebookLM (`~/Scripts/bin/sequoia-notebook`)**:
  - Estado y autenticación: `~/Scripts/bin/sequoia-notebook status` (si no está autenticado, pedir al usuario correr `nlm login`).
  - Listar cuadernos: `~/Scripts/bin/sequoia-notebook list --json`
  - Preguntar a un cuaderno (consultas de voz tipo "pregúntale a mi cuaderno de Geometría..."): `~/Scripts/bin/sequoia-notebook ask "<Cuaderno>" "<Pregunta>"`
  - Listar fuentes: `~/Scripts/bin/sequoia-notebook sources "<Cuaderno>" --json`
  - Añadir fuente (PDF, `.md`, URL o YouTube): `~/Scripts/bin/sequoia-notebook add-source "<Cuaderno>" "<ruta-o-url>"`
  - Reproducir Audio Overview con `mpv`: `~/Scripts/bin/sequoia-notebook audio-play "<Cuaderno>"`
- **Dotfiles Repo**: `~/Documents/Linux`
- **Desktop State & Frequent Folders** (`~/Scripts/bin/sequoia-fetch`):
  - Top 5 most used / recent folders (same data as `quick-folders.widget`, combining `zoxide` + recent folders): `~/Scripts/bin/sequoia-fetch folders`
  - Full dock snapshot (Pomodoro, Agenda, Geometry, Kandly, GitHub, Audio, System): `~/Scripts/bin/sequoia-fetch dock`
  - Flashcards status: `~/Scripts/bin/sequoia-fetch flashcards`

## 5. Window Management (AeroSpace) & Apps

- Switch workspace: `aerospace workspace <1..10>`
- List windows: `aerospace list-windows --all`
- Open Calendar: `~/Scripts/widgets/actions.sh open-notion-cal`
- Open Piano Studio: `~/Scripts/widgets/actions.sh open-piano`
- Open Antigravity CLI in Kitty: `~/Scripts/widgets/actions.sh open-agy`
- Connected cloud plugins: use `gcalendar` for Google Calendar, `gdrive` for Google Drive, and `notion` for Notion databases/pages whenever the user asks about schedules, documents, or tasks in those services.

## 5b. Impresión Wi-Fi (Brother DCP-T310 vía Acer Aspire)

- **Cola predeterminada en macOS (Wi-Fi local, IPP Everywhere PDF):** `DCPT310` (`ipp://Aspire.local:631/printers/DCPT310`). Funciona aunque la Aspire esté bloqueada o con la tapa cerrada (solo necesita estar encendida).
- **Respaldo fuera de casa (Tailscale):** si `Aspire.local` no responde pero Tailscale está activo, usar `lp -h aspire:631 -d DCPT310 "<archivo>"`.
- **Confirmación obligatoria antes de imprimir:** antes de ejecutar `lp`, verifica que el archivo exista (si el usuario señala un `.tex` y existe el `.pdf` compilado hermano, usa el `.pdf`; si es PDF, consulta páginas con `mdls -name kMDItemNumberOfPages -raw "<pdf>"` o `pdfinfo "<pdf>" | awk '/^Pages:/ {print $2}'`) y **confirma brevemente por voz** nombre del archivo, número de páginas, copias y si va en color o blanco y negro para evitar gastar papel o tinta por error.
- **Comandos exactos:**
  - Imprimir (color normal): `lp -d DCPT310 "<archivo>"`
  - Blanco y negro: `lp -d DCPT310 -o ColorModel=Gray "<archivo>"` (por Tailscale directo al servidor: usar `-o BRMonoColor=Mono`)
  - Borrador / ahorro de tinta: añadir `-o cupsPrintQuality=Draft`
  - Copias y rango de páginas: `-n <N>` y `-P <ej. 1-3>` (y `-o fit-to-page` para imágenes)
  - Estado y cola de impresión: `lpstat -p DCPT310 -o`
  - Cancelar trabajos: `cancel -a DCPT310` (pide confirmación si hay varios trabajos en cola)
  - Últimos PDFs descargados: `ls -t ~/Downloads/*.pdf 2>/dev/null | head -n 5`

## 6. Ada extras (Level 0)

- **Rutinas en una frase**:
  - `modo estudio` (o `activa el modo estudio`, `modo foco`, `modo concentración`): activa modo lectura, bloqueo de redes, Pomodoro, aplica el preset EQ y música de estudio aprendidos de la memoria de Ada (por defecto `Studio` y lofi), y difiere notificaciones WhatsApp no-VIP (salvo urgencias).
  - `modo descanso` (o `termina el modo estudio`): pausa el Pomodoro, desactiva bloqueo y modo lectura, detiene la música, regresa el EQ a `Standard` y anuncia el resumen de mensajes de WhatsApp diferidos durante el estudio.
- **Memoria persistente inteligente de Ada (Fase 1 + Fase 2)**:
  - Índice SQLite FTS5 (`~/.cache/sequoia-ada/memory.db`) sincronizado bidireccionalmente con `~/Notes/ada/memoria.md` (secciones `## Perfil`, `## Preferencias`, `## Contactos`, `## Proyectos y Hábitos`, `## Notas`) y resúmenes episódicos en `~/Notes/ada/episodios/YYYY-MM.md`.
  - Recuperación contextual (perfil core fijo + búsqueda FTS5 por consulta y ventana AeroSpace enfocada) + puente L0↔L1 (`working_memory.json`) con detección de cambios por `mtime` y consolidación asíncrona al expirar o reiniciar sesión.
  - Por voz: `recuerda que ...`, `guarda en perfil que ...`, `qué recuerdas sobre ...`, `qué tienes en tu memoria`, `olvida que ...` / `borra de tu memoria ...` (no `recuérdame ...`).
  - CLI para L1/L2: `~/Scripts/bin/sequoia-ada memory <add|search|list|forget|sync|cleanup|consolidate>`.
- **Revisión de salud del sistema**: `todo bien` / `revisa el sistema` / `diagnóstico` revisa Übersicht, servidor de Antigravity, BlackHole, presión de memoria libre y estado informativo de Kandly (`:8765`) y reproductor (`:8767`).
- **Atajos rápidos adicionales**:
  - Workspace AeroSpace: `workspace 3`, `ve al escritorio dos`, `espacio 1`.
  - Bluetooth: `conecta mis audífonos`, `desconecta mis moto buds` (usa `default_bt` aprendido de memoria si no se especifica dispositivo).
  - Preset EQ: `pon el ecualizador en estudio` (`Standard`, `Bass Boost`, `Vocal`, `Acoustic`, `Studio`, `Night`).
  - Apps: `abre geometría y física`, `abre el piano`.
- **Contexto de ventana enfocada**: los turnos L1/L2 inyectan automáticamente la app, título y workspace activo de AeroSpace (salvo cuando el foco está en Ada) junto con memoria relevante y acciones L0 recientes.
- **WhatsApp inteligente (widget + índice 50 chats + avisos agrupados + edición de borradores)**:
  - Widget y router en **Rust nativo**: `~/Scripts/bin/sequoia-fetch whatsapp` mantiene automáticamente un índice ligero de 50 chats (`~/.cache/sequoia-widgets/whatsapp_index.json`) con resolución de teléfonos `@lid` vía `ContactsV2.sqlite`/tablas LID y aliases.
  - Nuevas consultas CLI para L1/L2:
    - Hilo de un contacto: `~/Scripts/bin/sequoia-fetch whatsapp --chat "<Nombre>" --messages 15`
    - Búsqueda en mensajes: `~/Scripts/bin/sequoia-fetch whatsapp --search "<texto>"`
    - Actividad reciente: `~/Scripts/bin/sequoia-fetch whatsapp --since-minutes 60`
    - Borrador seguro desde L1/L2 (con confirmación por voz obligatoria): `~/Scripts/bin/sequoia-ada wa-draft --to "<Nombre>" --message "<Texto>"`
  - Agrupación de ráfagas (debounce 4.5 s): mensajes consecutivos del mismo contacto se agrupan y se leen completos sin truncar a un solo preview.
  - Notificaciones conscientes del contexto: favoritos/VIP avisan siempre; contactos no-VIP durante `modo estudio`/Pomodoro se acumulan para `modo descanso`, salvo detección de urgencia (`urgente`, `emergencia`, `llámame`, `ábreme`, 3+ mensajes seguidos).
  - Edición conversacional antes de confirmar envío: `"mejor dile <texto>"`, `"agrégale <texto>"`, `"mejor a <contacto>"`, además de `"sí"` / `"cancela"` y desambiguación interactiva cuando hay varios contactos similares.
  - Comandos Level 0: `tengo mensajes de whatsapp`, `quién me escribió`, `qué mensajes me llegaron`, `lee los mensajes de <Nombre>`, `qué me escribió <Nombre>`, `léelo`, `abre whatsapp con <Nombre>`, `avísame cuando me escriba <Nombre>`, `ya no me avises de <Nombre>`, `mis favoritos de whatsapp`.
- **Llamadas por teléfono, FaceTime y WhatsApp (siempre con confirmación por voz)**:
  - Por voz: `llama a <Contacto>`, `llama a <Contacto> por teléfono`, `llama a <Contacto> por WhatsApp`, `videollamada a <Contacto> por WhatsApp`, `llama a <Contacto> por FaceTime`, `llámale`.
  - Antes de marcar, Ada siempre pregunta confirmación y permite cambiar canal (`"mejor por whatsapp"`, `"con video"`, `"cancela"`).
  - Usa `tel://` (Continuity), `facetime-audio://`, `facetime://` o automatización segura por Accesibilidad en WhatsApp Desktop (`actions.sh call-whatsapp`, con respaldo seguro si no localiza el botón de llamada).
  - CLI para L1/L2: `~/Scripts/bin/sequoia-ada call-draft --to "<Nombre>" [--channel auto|phone|whatsapp|facetime|facetime_audio] [--video]`.

## 7. Safety Guardrails

Before executing destructive actions (deleting files, `rm -rf`, `git push --force`, `git reset --hard`, killing unknown processes, deleting calendar events, or sending external messages/emails), STOP and ask the user for explicit confirmation first.
