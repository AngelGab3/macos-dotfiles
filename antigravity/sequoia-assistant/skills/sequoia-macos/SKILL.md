---
name: sequoia-macos
description: >-
  Operates the user's macOS Sequoia dotfiles environment (AeroSpace tiling WM,
  Pomodoro timer, Chrome Social Lock, grayscale Reading Mode, Pywal16 wallpapers,
  YouTube Audio daemon on :8767, Audio/Bluetooth/EQ/Find Buds, Kandly local worker
  on :8765, Obsidian vaults in ~/Notes and ~/Documents/My_notes/vault, and
  Geometry_and_Physics). Use whenever the user asks Ada or Antigravity to control
  their Mac, focus tools, audio, music, wallpapers, daily notes, or Sequoia widgets.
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

## 6. Ada extras (Level 0)

- **Rutinas en una frase**:
  - `modo estudio` (o `activa el modo estudio`, `modo foco`, `modo concentración`): activa modo lectura, bloqueo de redes, Pomodoro, preset EQ `Studio` y música lofi.
  - `modo descanso` (o `termina el modo estudio`): pausa el Pomodoro, desactiva bloqueo y modo lectura, detiene la música y regresa el EQ a `Standard`.
- **Memoria persistente de Ada**: `~/Notes/ada/memoria.md`
  - Consulta este archivo para recordar preferencias del usuario (presets EQ, música, hábitos).
  - Cuando el usuario exprese una preferencia duradera, agrega una línea `- <texto> (YYYY-MM-DD)` bajo `## Notas`. Por voz: `recuerda que ...` / `guarda en tu memoria ...` (no `recuérdame ...`, que se trata como recordatorio).
- **Revisión de salud del sistema**: `todo bien` / `revisa el sistema` / `diagnóstico` revisa Übersicht, servidor de Antigravity, BlackHole, presión de memoria libre y estado informativo de Kandly (`:8765`) y reproductor (`:8767`).
- **Atajos rápidos adicionales**:
  - Workspace AeroSpace: `workspace 3`, `ve al escritorio dos`, `espacio 1`.
  - Bluetooth: `conecta mis audífonos`, `desconecta mis moto buds`.
  - Preset EQ: `pon el ecualizador en estudio` (`Standard`, `Bass Boost`, `Vocal`, `Acoustic`, `Studio`, `Night`).
  - Apps: `abre geometría y física`, `abre el piano`.
- **Contexto de ventana enfocada**: los turnos L1/L2 inyectan automáticamente la app, título y workspace activo de AeroSpace (salvo cuando el foco está en Ada).
- **WhatsApp (widget en arco + avisos conversacionales de Ada)**:
  - Widget y router en **Rust nativo**: `~/Scripts/bin/sequoia-fetch whatsapp --limit 6 --messages 7` y `~/Scripts/bin/sequoia-ada --worker` (ambos enlazan `libsqlite3` del sistema). `ada_router.py` hace `os.execv` automático hacia `sequoia-ada` para conservar los permisos TCC de `Ada.app` sin recompilar.
  - Favoritos de aviso: `~/.config/sequoia-ada/whatsapp_favorites.json` (se edita con la estrella `★` en el popover de `whatsapp.widget` o por voz). Los avisos de Ada corren en un hilo ligero dentro de `ada_router.py --worker` y **no** se silencian durante Pomodoro ni Social Lock.
  - Modo conversacional (`"conversational_read": true`): cuando escribe un favorito, Ada pregunta `"¿Quieres que te lo lea?"`, guarda la alerta temporal 60 s y abre el micrófono automáticamente para responder `"sí"`, `"léelo"` o `"no"` en Nivel 0.
  - Comandos Level 0: `tengo mensajes de whatsapp`, `quién me escribió`, `qué me escribió <Nombre>`, `léelo`, `abre whatsapp con <Nombre>`, `avísame cuando me escriba <Nombre>`, `ya no me avises de <Nombre>`, `mis favoritos de whatsapp`.
  - Requiere **Acceso total al disco** para `Übersicht.app` y `Ada.app` en Configuración del Sistema.

## 7. Safety Guardrails

Before executing destructive actions (deleting files, `rm -rf`, `git push --force`, `git reset --hard`, killing unknown processes, deleting calendar events, or sending external messages/emails), STOP and ask the user for explicit confirmation first.
