#!/bin/bash
# usage: disco-lleno.sh DIAL
# A tiny disk of its own, full: no change may leave a file cut, nor a copy
# that isn't whole. Needs kwriteconfig6. Touches nothing outside that disk.
[ "$1" = --inside ] || exec unshare -rm bash "$0" --inside "$(realpath "$1")"
D=$2; M=$(mktemp -d); mount -t tmpfs -o size=2m none "$M" || exit 1
export HOME=$M XDG_CONFIG_HOME=$M/cfg XDG_STATE_HOME=$M/st XDG_CACHE_HOME=$M/ca DBUS_SESSION_BUS_ADDRESS=unix:path=/nonexistent
unset WAYLAND_DISPLAY DISPLAY DIAL_CONFIG_DIR DIAL_STATE_DIR DIAL_CACHE_DIR
C=$M/cfg; mkdir -p "$C/dial/descriptors"; bad=0
printf '[A]\nb=1\nc=ñu\n' > "$C/zrc"; printf '# x\nb = 1\n' > "$C/z.toml"; printf '{"b": 1}\n' > "$C/z.json"
for f in kconfig:zrc toml:z.toml json:z.json; do n=${f%%:*}
    printf '[app]\nid="%s"\nname="%s"\n[[source]]\nid="f"\nformat="%s"\npath="$XDG_CONFIG_HOME/%s"\n[[setting]]\nid="b"\ntitle="B"\ntype="int"\nkey="b"\n' \
        $n $n $n "${f#*:}" > "$C/dial/descriptors/$n.toml"
done
echo 'group="A"' >> "$C/dial/descriptors/kconfig.toml"
for n in toml kconfig json; do "$D" set $n/b 2 || bad=1; done
for left in 0 1 2 3; do
    rm -f "$M/fill"; head -c 3m /dev/zero > "$M/fill" 2>/dev/null; truncate -s -$((left * 4096)) "$M/fill"
    for f in toml:z.toml kconfig:zrc json:z.json; do
        n=${f%%:*}; before=$(md5sum < "$C/${f#*:}")
        if "$D" set $n/b $((left + 5)) 2>/dev/null; then
            [ "$("$D" get $n/b)" = $((left + 5)) ] || { echo "$n: said yes, wasn't"; bad=1; }
        else
            [ "$before" = "$(md5sum < "$C/${f#*:}")" ] || { echo "$n: failed and changed"; bad=1; }
        fi
    done
done
[ -z "$(find "$M/st" -name '*-z*' -size 0)" ] || { echo "cut copies"; bad=1; }
[ -z "$(find "$C" -name '.*dial-*')" ] || { echo "leftovers"; bad=1; }
[ $bad = 0 ] && echo ok; exit $bad
