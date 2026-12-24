#!/bin/bash
# Instala Recado solo para tu usuario. No necesita sudo.
set -euo pipefail
cd "$(dirname "$(readlink -f "$0")")"
bin="$HOME/.local/bin"; apps="$HOME/.local/share/applications"; icons="$HOME/.local/share/icons/hicolor/scalable/apps"

if [[ ${1:-} == --quitar ]]; then
  rm -f "$bin/recado" "$apps/recado.desktop" "$icons/recado.svg"
  echo "Recado desinstalado. Tus archivos .http siguen donde estaban."
  exit 0
fi

origen=./recado
if [[ ${1:-} == --compilar ]]; then
  command -v cargo >/dev/null || { echo "Falta Rust. Instálalo con: omarchy install dev-env rust"; exit 1; }
  cargo build --release --locked
  origen=./target/release/recado
fi
"$origen" --version >/dev/null || { echo "El programa no arranca en este equipo. Prueba: ./instalar.sh --compilar"; exit 1; }

mkdir -p "$bin" "$apps" "$icons"
install -m 755 "$origen" "$bin/recado"
install -m 644 recado.svg "$icons/recado.svg"
cat > "$apps/recado.desktop" <<D
[Desktop Entry]
Type=Application
Name=Recado
Comment=Cliente HTTP para archivos .http
Exec="$bin/recado"
Icon=$icons/recado.svg
Categories=Development;
Keywords=http;api;rest;curl;
StartupWMClass=recado
D
echo "Listo. Abre Recado desde Win + Espacio."
