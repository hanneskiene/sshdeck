#!/bin/sh
# Builds SSH Deck and installs it for the current user (~/.local).
set -e
cd "$(dirname "$0")"
cargo build --release
install -Dm755 target/release/sshdeck "$HOME/.local/bin/sshdeck"
# Absolute Exec path: launchers started by the WM (i3, dmenu) often lack ~/.local/bin in PATH.
mkdir -p "$HOME/.local/share/applications"
sed "s|^Exec=sshdeck|Exec=$HOME/.local/bin/sshdeck|" data/sshdeck.desktop \
    > "$HOME/.local/share/applications/sshdeck.desktop"
for d in data/icons/*/; do
    size=$(basename "$d")
    install -Dm644 "$d/sshdeck.png" "$HOME/.local/share/icons/hicolor/$size/apps/sshdeck.png"
done
gtk-update-icon-cache -q "$HOME/.local/share/icons/hicolor" 2>/dev/null || true
echo "Installed: ~/.local/bin/sshdeck"
