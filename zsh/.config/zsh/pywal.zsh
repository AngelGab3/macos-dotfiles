# Sequoia Monochrome Light shell integration & dotfiles aliases
# In Kitty, kitty.conf natively includes current-theme.conf / colors-kitty.conf,
# so we only replay escape sequences in other terminals (avoids p10k instant prompt noise).
if [[ "$TERM" != "xterm-kitty" && -f "$HOME/.cache/wal/sequences" && -t 1 ]]; then
  command cat "$HOME/.cache/wal/sequences"
fi

# CLI tools matched to Sequoia Monochrome Light
export BAT_THEME="ansi"
export FZF_DEFAULT_OPTS="--color=light,bg:#edeef2,fg:#282930,hl:#525666,bg+:#d5d5df,fg+:#282930,hl+:#25262d,info:#5f6370,prompt:#282930,pointer:#282930,marker:#525666,spinner:#5f6370,header:#454752,border:#d4d5dc"
export LG_CONFIG_FILE="$HOME/.config/lazygit/config.yml"

# Powerlevel10k Sequoia Monochrome Light overrides (high contrast on #edeef2)
typeset -g POWERLEVEL9K_OS_ICON_BACKGROUND=7
typeset -g POWERLEVEL9K_OS_ICON_FOREGROUND=255
typeset -g POWERLEVEL9K_DIR_BACKGROUND=4
typeset -g POWERLEVEL9K_DIR_FOREGROUND=255
typeset -g POWERLEVEL9K_DIR_SHORTENED_FOREGROUND=253
typeset -g POWERLEVEL9K_DIR_ANCHOR_FOREGROUND=255
typeset -g POWERLEVEL9K_VCS_CLEAN_BACKGROUND=0
typeset -g POWERLEVEL9K_VCS_CLEAN_FOREGROUND=7
typeset -g POWERLEVEL9K_VCS_MODIFIED_BACKGROUND=8
typeset -g POWERLEVEL9K_VCS_MODIFIED_FOREGROUND=255
typeset -g POWERLEVEL9K_VCS_UNTRACKED_BACKGROUND=4
typeset -g POWERLEVEL9K_VCS_UNTRACKED_FOREGROUND=255
typeset -g POWERLEVEL9K_PROMPT_CHAR_OK_{VIINS,VICMD,VIVIS,VIOWR}_FOREGROUND=4
typeset -g POWERLEVEL9K_PROMPT_CHAR_ERROR_{VIINS,VICMD,VIVIS,VIOWR}_FOREGROUND=1

# Aliases
alias walnext="$HOME/Scripts/set_wallpaper.sh"
alias readmode="$HOME/Scripts/toggle_reading_mode.sh"
alias pomo="$HOME/Scripts/bin/sequoia-pomo"
alias doctor="$HOME/Scripts/bin/sequoia-doctor"
alias showcase="$HOME/Scripts/widgets/actions.sh showcase-toggle"
alias focus="$HOME/Scripts/widgets/actions.sh focus-toggle"
alias qnote="$HOME/Scripts/widgets/actions.sh quick-note"
alias theme="$HOME/Scripts/set_wallpaper.sh --preset"
alias desktop-hide="defaults write com.apple.finder CreateDesktop -bool false && killall Finder"
alias desktop-show="defaults write com.apple.finder CreateDesktop -bool true && killall Finder"
alias lg="lazygit"
alias piano="uv run --project $HOME/Documents/piano-studio piano-studio"
alias comandos="$HOME/Scripts/bin/sequoia-comandos"
alias atajos="$HOME/Scripts/bin/sequoia-comandos"
alias ayuda="$HOME/Scripts/bin/sequoia-comandos"
alias ag="agy"
alias ai="agy"
alias finder="f"
alias nb="$HOME/Scripts/bin/sequoia-notebook"
alias notebook="$HOME/Scripts/bin/sequoia-notebook"

# Sequoia Finder TUI (cambia el directorio de la terminal al salir)
f() {
  local tmp target
  tmp="$(mktemp -t sfinder_cwd.XXXXXX)"
  "$HOME/Scripts/bin/sequoia-finder" "$@" --cwd-file "$tmp"
  if [[ -f "$tmp" ]]; then
    target="$(command cat "$tmp")"
    command rm -f "$tmp"
    if [[ -n "$target" && -d "$target" && "$target" != "$PWD" ]]; then
      builtin cd -- "$target"
    fi
  fi
}

# Antigravity CLI helpers (Sequoia terminal workflow)
ada() {
  if [[ $# -eq 0 ]]; then
    "$HOME/Scripts/ada/ada_ctl.sh" toggle
    return $?
  fi
  /usr/bin/python3 "$HOME/Scripts/ada/ada_router.py" "$@"
}

ask() {
  if [[ $# -eq 0 ]]; then
    echo "Uso: ask <pregunta>" >&2
    return 1
  fi
  agy -p "$*"
}

gdiff() {
  local diff_out
  diff_out=$(git diff)
  if [[ -z "$diff_out" ]]; then
    diff_out=$(git diff --staged)
  fi
  if [[ -z "$diff_out" ]]; then
    echo "No hay cambios en git diff ni en staged." >&2
    return 1
  fi
  print -r -- "$diff_out" | agy -p "Revisa este git diff de forma concisa en español: posibles bugs, mejoras y resumen breve."
}

# Modern terminal integrations
command -v zoxide >/dev/null 2>&1 && eval "$(zoxide init zsh)"
command -v fzf >/dev/null 2>&1 && source <(fzf --zsh)

# Zsh autosuggestions (muted slate readable on #edeef2)
if [[ -f /opt/homebrew/share/zsh-autosuggestions/zsh-autosuggestions.zsh ]]; then
  ZSH_AUTOSUGGEST_HIGHLIGHT_STYLE='fg=#8b8f9c'
  source /opt/homebrew/share/zsh-autosuggestions/zsh-autosuggestions.zsh
fi

# Zsh syntax highlighting (must be sourced last)
if [[ -f /opt/homebrew/share/zsh-syntax-highlighting/zsh-syntax-highlighting.zsh ]]; then
  source /opt/homebrew/share/zsh-syntax-highlighting/zsh-syntax-highlighting.zsh
  ZSH_HIGHLIGHT_STYLES[command]='fg=#282930,bold'
  ZSH_HIGHLIGHT_STYLES[builtin]='fg=#282930,bold'
  ZSH_HIGHLIGHT_STYLES[alias]='fg=#282930,bold'
  ZSH_HIGHLIGHT_STYLES[function]='fg=#282930,bold'
  ZSH_HIGHLIGHT_STYLES[unknown-token]='fg=#525666,underline'
  ZSH_HIGHLIGHT_STYLES[path]='fg=#454752,underline'
  ZSH_HIGHLIGHT_STYLES[single-quoted-argument]='fg=#5f6370'
  ZSH_HIGHLIGHT_STYLES[double-quoted-argument]='fg=#5f6370'
fi
