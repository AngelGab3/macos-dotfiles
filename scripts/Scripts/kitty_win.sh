#!/usr/bin/env bash
# Abre una nueva ventana OS de Kitty reutilizando una única instancia en el Dock
has_dir=0
for arg in "$@"; do
  case "$arg" in
    --directory|--directory=*|-d|-d*)
      has_dir=1
      break
      ;;
  esac
done

if [[ "$has_dir" -eq 1 ]]; then
  exec /Applications/kitty.app/Contents/MacOS/kitty --single-instance --instance-group main "$@"
else
  exec /Applications/kitty.app/Contents/MacOS/kitty --single-instance --instance-group main --directory "$HOME" "$@"
fi
