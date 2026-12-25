#!/usr/bin/env bash
# Changes and undoes every setting on a real Plasma, in containers.
# usage: plasma-real.sh [debian13] [ubuntu2404] [tumbleweed] [fedora44]
set -euo pipefail
cd "$(dirname "$0")/../.."
OUT=$PWD/target/plasma-real; mkdir -p "$OUT" target/portable/home
# A battery, so its pages are there too.
mkdir -p "$OUT/power/BAT0"; echo Battery > "$OUT/power/BAT0/type"; echo System > "$OUT/power/BAT0/scope"
docker run --rm --user "$(id -u):$(id -g)" -v "$PWD:/src" -v "$PWD/target/portable:/cache" \
    -v "$HOME/.cargo/registry:/cache/cargo/registry" -e HOME=/cache/home -e CARGO_HOME=/cache/cargo \
    -e CARGO_TARGET_DIR=/cache/target dial-build \
    sh -c 'cargo test -p dial-core --test sweep --no-run --message-format=json 2>/dev/null | grep -o "\"executable\":\"[^\"]*" | tail -1 | cut -d\" -f4 | xargs -I{} cp {} /src/target/plasma-real/sweep'
APT='export DEBIAN_FRONTEND=noninteractive; apt-get update -q; apt-get install -y -q --no-install-recommends dbus-daemon'
KDE5="$APT plasma-desktop plasma-workspace kwin-wayland libkf5config-bin kde-config-gtk-style powerdevil systemsettings kscreen"
KDE6="$APT plasma-desktop plasma-workspace kwin-wayland libkf6config-bin kde-config-gtk-style powerdevil systemsettings kscreen"
declare -A SETUP=([debian13]=$KDE6 [ubuntu2404]=$KDE5
    [tumbleweed]='zypper -n install --no-recommends plasma6-desktop plasma6-workspace kwin6 kf6-kconfig powerdevil6 systemsettings6 kscreen6 dbus-1-daemon'
    [fedora44]='dnf install -y --setopt=install_weak_deps=False plasma-desktop plasma-workspace kwin kf6-kconfig powerdevil plasma-systemsettings kscreen dbus-daemon')
for n in "${@:-debian13}"; do
    (
        # Installing takes minutes: once. Remove with: docker rmi $(docker images -q dial-plasma)
        docker image inspect "dial-plasma:$n" >/dev/null 2>&1 || docker build -q -t "dial-plasma:$n" - >/dev/null 2>&1 <<D
FROM banco:$n
RUN ${SETUP[$n]} >/dev/null 2>&1
RUN useradd -m prueba && install -d -m700 -o prueba /run/prueba
D
        timeout 900 docker run --rm -e LANG=C.UTF-8 -v "$OUT:/out" -v "$OUT/power:/sys/class/power_supply:ro" -u prueba -e HOME=/home/prueba -e XDG_RUNTIME_DIR=/run/prueba \
            -e XDG_CURRENT_DESKTOP=KDE -e QT_QPA_PLATFORM=offscreen -w /home/prueba "dial-plasma:$n" \
            dbus-run-session -- /out/sweep --ignored --nocapture >"$OUT/$n.log" 2>&1 || true
    ) &
done
wait
for n in "${@:-debian13}"; do echo "== $n"; grep "^Plasma\|^changed\|^  \|FAILED\|panicked" "$OUT/$n.log"; done
