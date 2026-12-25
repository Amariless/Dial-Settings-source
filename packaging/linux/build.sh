#!/usr/bin/env bash
# Builds the AppImage, .deb, .rpm and .tar.gz into dist/. Publishes nothing.
#   packaging/linux/build.sh
set -euo pipefail
cd "$(dirname "$0")/../.."
if [ "${1:-}" != --inside ]; then
    docker build -q -t dial-build packaging/linux >/dev/null
    mkdir -p target/portable/home dist "$HOME/.cargo/registry"
    tools/licencias.py > target/portable/THIRD-PARTY.txt
    # Inside, paths are /src and /cache: no personal path reaches the program.
    docker run --rm --user "$(id -u):$(id -g)" -v "$PWD:/src" -v "$PWD/target/portable:/cache" \
        -v "$HOME/.cargo/registry:/cache/cargo/registry" \
        -e HOME=/cache/home -e CARGO_HOME=/cache/cargo -e CARGO_TARGET_DIR=/cache/target \
        dial-build packaging/linux/build.sh --inside
    ! grep -aqF "$HOME" target/portable/target/release/dial || { echo "The program contains $HOME" >&2; exit 1; }
    exit
fi

umask 022
V=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
ID=io.github.Amariless.DialSettings
W=/cache/packages; rm -rf $W dist/*; mkdir -p $W
cargo build --release --locked -p dial
BIN=/cache/target/release/dial
need=$(objdump -T $BIN | grep -oE 'GLIBC_[0-9.]+' | sort -Vu | tail -1)
[ "$(printf '%s\nGLIBC_2.35\n' "$need" | sort -V | tail -1)" = GLIBC_2.35 ] || { echo "Needs $need" >&2; exit 1; }

R=$W/root
install -Dm755 $BIN $R/usr/bin/dial
install -Dm644 -t $R/usr/share/applications packaging/linux/$ID.desktop
install -Dm644 -t $R/usr/share/icons/hicolor/scalable/apps packaging/linux/$ID.svg
install -Dm644 -t $R/usr/share/icons/hicolor/256x256/apps packaging/linux/$ID.png
install -Dm644 -t $R/usr/share/metainfo packaging/linux/$ID.metainfo.xml
desktop-file-validate $R/usr/share/applications/$ID.desktop
appstreamcli validate --no-net $R/usr/share/metainfo/$ID.metainfo.xml
LEGAL="LICENSE CREDITS.md /cache/THIRD-PARTY.txt"
SUM="All your KDE Plasma settings in one place"
LONG="Finds the settings of Plasma, of your programs and of projects such as Caelestia,
 groups them by what they do, and saves a copy before every change."

D=$W/deb; cp -a $R $D; mkdir -p $D/DEBIAN
install -Dm644 LICENSE $D/usr/share/doc/dial-settings/copyright
install -Dm644 -t $D/usr/share/doc/dial-settings CREDITS.md /cache/THIRD-PARTY.txt
# The window system's libraries are loaded while running, so no tool finds them.
cat > $D/DEBIAN/control <<C
Package: dial-settings
Version: $V
Architecture: amd64
Maintainer: Amariless <179225926+Amariless@users.noreply.github.com>
Section: kde
Priority: optional
Installed-Size: $(du -sk $D/usr | cut -f1)
Depends: libc6 (>= ${need#GLIBC_}), libgcc-s1, libfontconfig1, libxkbcommon0, libxkbcommon-x11-0, libwayland-client0, libx11-6, libx11-xcb1, libxcursor1, libxi6
Recommends: plasma-desktop, systemsettings, kde-cli-tools, libkf6config-bin
Suggests: curl, pulseaudio-utils, power-profiles-daemon
Homepage: https://github.com/Amariless/Dial-Settings
Description: $SUM
 $LONG
C
dpkg-deb --root-owner-group -Zxz -b $D dist/dial-settings_${V}_amd64.deb

cat > $W/dial.spec <<S
Name: dial-settings
Version: $V
Release: 1
Summary: $SUM
License: MIT
URL: https://github.com/Amariless/Dial-Settings
AutoReqProv: no
# Library names, not package names: Fedora and openSUSE call them differently.
Requires: libc.so.6($need)(64bit), libgcc_s.so.1()(64bit), libfontconfig.so.1()(64bit), libxkbcommon.so.0()(64bit), libxkbcommon-x11.so.0()(64bit)
Requires: libwayland-client.so.0()(64bit), libX11.so.6()(64bit), libX11-xcb.so.1()(64bit), libXcursor.so.1()(64bit), libXi.so.6()(64bit)
%define _build_id_links none
%define _binary_payload w19.zstdio
%description
$LONG
%install
cp -a $R/. %{buildroot}/
cd /src && install -Dm644 -t %{buildroot}/usr/share/licenses/dial-settings $LEGAL
%files
/usr/bin/dial
/usr/share/applications/$ID.desktop
/usr/share/metainfo/$ID.metainfo.xml
/usr/share/icons/hicolor/scalable/apps/$ID.svg
/usr/share/icons/hicolor/256x256/apps/$ID.png
%license /usr/share/licenses/dial-settings
S
rpmbuild -bb --quiet --define "_topdir $W/rpm" $W/dial.spec
cp $W/rpm/RPMS/x86_64/*.rpm dist/dial-settings-$V-1.x86_64.rpm

# The AppImage carries only the program: what it needs is in every desktop.
# No LD_LIBRARY_PATH either, so KDE's own tools run as always.
A=$W/AppDir; cp -a $R $A
install -Dm644 -t $A/usr/share/doc/dial-settings $LEGAL
ln -s usr/bin/dial $A/AppRun
cp $A/usr/share/applications/$ID.desktop $A/usr/share/icons/hicolor/256x256/apps/$ID.png $A/
ln -s $ID.png $A/.DirIcon
mksquashfs $A $W/app.squashfs -root-owned -noappend -quiet -no-progress -comp zstd -Xcompression-level 19 -b 256K
cat /opt/appimage-runtime $W/app.squashfs > dist/Dial-Settings-x86_64.AppImage
chmod 755 dist/Dial-Settings-x86_64.AppImage

T=$W/dial-settings-$V; cp -a $R $T; cp $LEGAL $T/
tar -C $W --owner=0 --group=0 -czf dist/dial-settings-$V-x86_64.tar.gz dial-settings-$V

# The recipe for Arch, with the sum of what it downloads.
sum=$(sha256sum dist/dial-settings-$V-x86_64.tar.gz | cut -d' ' -f1)
sed "s/^pkgver=.*/pkgver=$V/; s/^sha256sums=.*/sha256sums=('$sum')/" packaging/linux/PKGBUILD > dist/PKGBUILD

(cd dist && sha256sum -- * > /cache/SHA256SUMS && mv /cache/SHA256SUMS .)
echo "Needs $need"; ls -lh dist
