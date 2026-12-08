#!/bin/sh
# Installs SSH Deck for the current user (~/.local).
# From a release tarball it installs the bundled binary; from a source checkout it builds first.
set -e
cd "$(dirname "$0")"
if [ -f Cargo.toml ]; then
    cargo build --release
    bin=target/release/sshdeck
else
    bin=./sshdeck
fi
install -Dm755 "$bin" "$HOME/.local/bin/sshdeck"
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
