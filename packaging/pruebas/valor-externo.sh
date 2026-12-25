#!/bin/bash
# usage: valor-externo.sh DIAL
# A value read by a command changes outside while the window is open: coming
# back to the window has to show the new one. Isolated, like ventana-aislada.sh.
here=$(dirname "$(realpath "$0")"); T=$(mktemp -d); mkdir "$T/cfg"; echo uno > "$T/v"
cat > "$T/x.toml" <<END
[app]
id = "x"
name = "X"
topic = "system"
page = "X"
[[source]]
id = "c"
format = "command"
[[setting]]
id = "v"
title = "V"
type = "string"
read = ["cat", "$T/v"]
write = ["true", "{value}"]
END
S=$T D=${D:-61} DESC=$T/x.toml PAGE=x/v WAIT=9 TMO=90 DIAL_BIN=$(realpath "$1") \
  EXTRA="xdotool mousemove 640 400; sleep .5; shot a; echo dos > $T/v; xdotool mousemove 1 1; sleep 4
         xdotool mousemove 640 400 click 1; sleep 2; shot b" "$here/ventana-aislada.sh" "$T/cfg"
n=$(compare -metric AE "$T/a.png" "$T/b.png" null: 2>&1 | cut -d' ' -f1)
rm -rf "$T"
[ "${n%%.*}" -gt 20 ] 2>/dev/null && echo ok || { echo "still the old value ($n)"; exit 1; }
