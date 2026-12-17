#!/bin/sh
set -eu
here=$(cd "$(dirname "$0")" && pwd)
app_id=io.github.eibrahim95.omnigent_native
bin_dir="${HOME}/.local/bin"
apps_dir="${XDG_DATA_HOME:-${HOME}/.local/share}/applications"
icons_dir="${XDG_DATA_HOME:-${HOME}/.local/share}/icons/hicolor/scalable/apps"

mkdir -p "$bin_dir" "$apps_dir" "$icons_dir"
install -m 755 "$here/omnigent_native" "$bin_dir/omnigent_native"
install -m 644 "$here/$app_id.desktop" "$apps_dir/$app_id.desktop"
install -m 644 "$here/$app_id.svg" "$icons_dir/$app_id.svg"
command -v update-desktop-database >/dev/null 2>&1 && update-desktop-database "$apps_dir" || true

echo "Installed omnigent_native to $bin_dir."
case ":$PATH:" in
  *":$bin_dir:"*) ;;
  *) echo "Add $bin_dir to PATH to start it from a terminal." ;;
esac
