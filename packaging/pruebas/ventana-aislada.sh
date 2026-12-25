#!/bin/bash
# usage: ventana-aislada.sh CFGDIR  (EXTRA = xdotool steps; app sees CFGDIR as config home)
# Both compositors get a throwaway config so the user's files are never touched.
S=${S:-/tmp/dial-pruebas}; export S; mkdir -p "$S"
export REAL_CFG=$1 KW=$S/kwcfg-$$; mkdir -p $KW/a $KW/b $KW/dial; PREFS=${PREFS-'updates = false\n'}; [ -n "$PREFS" ] && { printf "$PREFS" > $KW/dial/dial.toml; mkdir -p $KW/state; touch $KW/state/welcomed; }
cat > $S/inner-$$.sh <<'IN'
#!/bin/bash
S=${S:-/tmp/dial-pruebas}; export S; mkdir -p "$S"
Xwayland :${D:-57} -geometry ${W:-1280}x${HH:-860} >/dev/null 2>&1 &
sleep 1.5
export DISPLAY=:${D:-57}; unset WAYLAND_DISPLAY
XDG_CONFIG_HOME=$KW/b kwin_wayland --x11-display :${D:-57} --socket wl-in${D:-57} --width ${W:-1280} --height ${HH:-860} --no-lockscreen >$S/kwin-in-${D:-57}.log 2>&1 &
KWP=$!; sleep 3
[ -n "$DESC" ] && mkdir -p $KW/dial/descriptors && cp $DESC $KW/dial/descriptors/
XDG_CONFIG_HOME=$REAL_CFG DIAL_CACHE_DIR=${CACHE:-$S/cache} DIAL_STATE_DIR=$KW/state DIAL_CONFIG_DIR=$KW/dial WAYLAND_DISPLAY=wl-in${D:-57} DISPLAY= "${DIAL_BIN}" ${PAGE:+--at "$PAGE"} $ARGS >$S/app-${D:-57}.log 2>&1 &
APP=$!
sleep ${WAIT:-2.5}
shot() { import -display :${D:-57} -window root "$S/$1.png"; }
click() { xdotool mousemove $1 $2 click 1; sleep ${3:-.5}; }
hot() { xdotool keydown ctrl; sleep .1; xdotool key $1; sleep .1; xdotool keyup ctrl; sleep .4; }
eval "$EXTRA"
cp -r $KW/dial $S/dialout-${D:-57} 2>/dev/null; kill $APP $KWP; sleep .3
IN
chmod +x $S/inner-$$.sh
XDG_CONFIG_HOME=$KW/a timeout ${TMO:-60} dbus-run-session -- kwin_wayland --virtual --no-lockscreen --width ${W:-1280} --height ${HH:-860} --exit-with-session $S/inner-$$.sh >/dev/null 2>&1
rm -rf $KW $S/inner-$$.sh
