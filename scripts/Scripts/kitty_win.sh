#!/usr/bin/env bash
# Abre una nueva ventana OS de Kitty reutilizando una única instancia en el Dock
exec /Applications/kitty.app/Contents/MacOS/kitty --single-instance --instance-group main "$@"
