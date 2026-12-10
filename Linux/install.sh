#!/bin/sh
set -eu
source_dir="$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)"
data_dir="${XDG_DATA_HOME:-$HOME/.local/share}"
app_dir="$data_dir/reelsignal-app"
desktop_dir="$data_dir/applications"

if [ ! -x "$source_dir/reelsignal-engine" ]; then
    printf '%s\n' 'Run this installer from the extracted Linux build.' >&2
    exit 1
fi
# Install missing runtime packages on Debian-based systems before registering the app.
if command -v apt-get >/dev/null 2>&1 && command -v dpkg-query >/dev/null 2>&1; then
    missing=""
    for package in python3-gi gir1.2-gtk-3.0 gir1.2-ayatanaappindicator3-0.1 librsvg2-common xdg-utils libcurl4 ca-certificates; do
        if [ "$package" = libcurl4 ] && dpkg-query -W -f='${Status}' libcurl4t64 2>/dev/null | grep -qx 'install ok installed'; then
            continue
        fi
        if ! dpkg-query -W -f='${Status}' "$package" 2>/dev/null | grep -qx 'install ok installed'; then
            missing="$missing $package"
        fi
    done
    if [ -n "$missing" ]; then
        printf 'Installing missing dependencies:%s\n' "$missing"
        if [ "$(id -u)" -eq 0 ]; then
            apt-get update
            # Package names come from the fixed list above.
            apt-get install -y $missing
        elif command -v sudo >/dev/null 2>&1; then
            sudo apt-get update
            sudo apt-get install -y $missing
        else
            printf '%s\n' 'Install the missing packages above with your package manager, then run this installer again.' >&2
            exit 1
        fi
    fi
fi
if ! /usr/bin/python3 -c 'import gi; gi.require_version("Gtk", "3.0")' 2>/dev/null; then
    printf '%s\n' 'Install Python GObject and GTK 3 before running this installer.' >&2
    exit 1
fi

mkdir -p "$app_dir" "$desktop_dir"
install -m 755 "$source_dir/reelsignal-engine" "$source_dir/reelsignal.py" "$app_dir/"
install -m 644 "$source_dir/"*.svg "$app_dir/"
if [ -f "$source_dir/version" ]; then
    install -m 644 "$source_dir/version" "$app_dir/"
fi
if [ -f "$source_dir/tmdb-read-token" ]; then
    install -m 600 "$source_dir/tmdb-read-token" "$app_dir/"
fi
/usr/bin/python3 - "$app_dir" "$desktop_dir" <<'PY'
from pathlib import Path
import sys

app_dir, desktop_dir = map(Path, sys.argv[1:])
# Exec quoting and desktop entry escaping are separate parsing layers.
path = str(app_dir / "reelsignal.py")
path = "".join("\\" + char if char in '\\"$`' else char for char in path)
path = path.replace("\\", "\\\\").replace("%", "%%")
entry = f"""[Desktop Entry]
Type=Application
Name=ReelSignal
Comment=Share your playback on Discord
Exec="{path}" %u
Icon={app_dir}/reelsignal.svg
Terminal=false
Categories=AudioVideo;
MimeType=x-scheme-handler/reelsignal;
"""
(desktop_dir / "org.valhalladev.ReelSignal.desktop").write_text(entry)
PY
xdg-mime default org.valhalladev.ReelSignal.desktop x-scheme-handler/reelsignal
printf '%s\n' 'Installed ReelSignal. Open it from your application launcher.'
