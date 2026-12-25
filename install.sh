#!/bin/sh
# ./install.sh              build and install for this user
# ./install.sh --uninstall  remove it; your settings and edits stay
set -eu
cd "$(dirname "$0")"

id=io.github.Amariless.DialSettings
bin="$HOME/.local/bin"
share="${XDG_DATA_HOME:-$HOME/.local/share}"

if [ "${1:-}" = --uninstall ]; then
    rm -f "$bin/dial" "$share/applications/$id.desktop" "$share/icons/hicolor/scalable/apps/$id.svg"
    echo "Dial Settings removed. Your edits are still in ~/.config/dial."
    exit
fi

cargo build --release --locked -p dial
install -Dm755 target/release/dial "$bin/dial"
install -Dm644 packaging/linux/$id.svg "$share/icons/hicolor/scalable/apps/$id.svg"
install -Dm644 packaging/linux/$id.desktop "$share/applications/$id.desktop"
# The menu may not look in ~/.local/bin.
sed -i "s|^Exec=dial|Exec=\"$bin/dial\"|" "$share/applications/$id.desktop"
echo "Done. Open Dial Settings from the menu or run: $bin/dial"
