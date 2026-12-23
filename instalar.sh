#!/usr/bin/env bash
# Instala MiauJoy en un paso (CachyOS/Arch y otras distribuciones x86-64):
#   curl -fsSL https://raw.githubusercontent.com/Mcatdos/MiauJoy/main/instalar.sh | bash
set -euo pipefail

BASE="${MIAUJOY_UPDATE_URL:-https://raw.githubusercontent.com/Mcatdos/MiauJoy/main/release}"

if [[ $EUID -eq 0 ]]; then
    echo "Ejecútalo con tu usuario normal, sin sudo (se pedirá la contraseña cuando haga falta)." >&2
    exit 1
fi
if [[ $(uname -m) != x86_64 ]]; then
    echo "MiauJoy solo está compilado para x86-64." >&2
    exit 1
fi

TMP=$(mktemp -d)
trap 'rm -rf "$TMP"' EXIT
APP="$TMP/MiauJoy-x86_64.AppImage"

echo ">> Descargando MiauJoy…"
curl -fsSL -o "$TMP/manifest.json" "$BASE/manifest.json"
curl -fL --progress-bar -o "$APP" "$BASE/MiauJoy-x86_64.AppImage"
SHA=$(sed -n 's/.*"sha256": *"\([0-9a-f]\{64\}\)".*/\1/p' "$TMP/manifest.json")
if ! echo "$SHA  $APP" | sha256sum --check --status; then
    echo "La descarga no coincide con la publicada. Inténtalo de nuevo en unos minutos." >&2
    exit 1
fi
chmod +x "$APP"

echo ">> Instalando (te pedirá tu contraseña para preparar el Bluetooth y los permisos)…"
"$APP" --install
echo
echo "Abre «MiauJoy» desde el menú de aplicaciones."
