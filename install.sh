#!/bin/sh
# ./install.sh              build and install for this user, plus the root helper
# ./install.sh --user       skip the helper (system files become read-only)
# ./install.sh --uninstall  remove all of it; your settings and edits stay
set -eu
cd "$(dirname "$0")"

bin="$HOME/.local/bin"
share="${XDG_DATA_HOME:-$HOME/.local/share}"
helper=/usr/lib/dial/dial-helper
policy=/usr/share/polkit-1/actions/org.dial.helper.policy

if [ "${1:-}" = --uninstall ]; then
    rm -f "$bin/dial" "$share/applications/dial.desktop" "$share/icons/hicolor/scalable/apps/dial.svg"
    if [ -e "$helper" ] || [ -e "$policy" ]; then
        sudo rm -f "$helper" "$policy"
        sudo rmdir /usr/lib/dial 2>/dev/null || true
    fi
    echo "Dial removed. Your edits are still in ~/.config/dial."
    exit
fi

cargo build --release --locked
install -Dm755 target/release/dial "$bin/dial"
install -Dm644 packaging/dial.svg "$share/icons/hicolor/scalable/apps/dial.svg"
install -Dm644 packaging/dial.desktop "$share/applications/dial.desktop"
# The menu may not look in ~/.local/bin.
sed -i "s|^Exec=dial|Exec=\"$bin/dial\"|" "$share/applications/dial.desktop"

if [ "${1:-}" != --user ]; then
    # Owned by root, so no program of yours can replace what runs as root.
    echo "Installing the helper that edits system files (asks for your password)"
    sudo install -Dm755 -o root -g root target/release/dial-helper "$helper"
    sudo install -Dm644 -o root -g root packaging/org.dial.helper.policy "$policy"
fi
echo "Done. Open Dial from the menu or run: $bin/dial"
