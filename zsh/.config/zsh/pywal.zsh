# Pywal16 shell integration & dotfiles aliases
# In Kitty, kitty.conf natively includes ~/.cache/wal/colors-kitty.conf,
# so we only replay escape sequences in other terminals (avoids p10k instant prompt noise).
if [[ "$TERM" != "xterm-kitty" && -f "$HOME/.cache/wal/sequences" && -t 1 ]]; then
  command cat "$HOME/.cache/wal/sequences"
fi

alias walnext="$HOME/Scripts/set_wallpaper.sh"
alias readmode="$HOME/Scripts/toggle_reading_mode.sh"
alias pomo="$HOME/Scripts/pomodoro.py"
