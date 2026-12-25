#!/usr/bin/env python3
"""Every text of Dial, written in Spanish in the code and in data/.

usage: textos.py            counts what each language lacks
       textos.py LANG       prints what LANG lacks, one JSON string per line
       textos.py --prune    also removes translations nobody uses
"""
import json, pathlib, re, sys, tomllib

repo = pathlib.Path(__file__).resolve().parent.parent
KEYS = {"title", "description", "page", "section", "unit", "t", "d", "p", "s", "name", "label"}
# Names of programs, technologies and units are the same everywhere.
SAME = re.compile(r"[\W\d_]*|(K|ms|px|s|%|×|°|min|GiB|MiB|Hz|HDR|HTTPS?|FTP|SOCKS|DNS|KRunner|Konsole|Git|GitHub|Dial|Discover|"
                  r"Spectacle|Gwenview|KCalc|Caelestia|Krohnkite|OpenGL|Vulkan|Flatpak|Hack|Scripts|OSD|Quick Share|Dock|Ollama|Bluetooth|"
                  r"English|Español|Português|Français|Deutsch|Italiano|Plasma|PipeWire|CPU|GPU|Swap|Wi-Fi|KWin|XKB|Paru|Pacman|"
                  r"Meta|Alt|KiB|W|px/s|NVIDIA|[\d,]+ kHz)")
# Words of other formats that look like interface texts in the Rust code.
ENGLISH = set("""Modes|Scale|Rotation|Vrr|Name|Comment|Hidden|Id|Description|Category|Icon|Plugins|Accessibility|Focus|Candy|Tools|
Development|Brightness control|Wide Color Gamut|Window Management|Window Open/Close Animation|Minimize Animation|
Virtual Desktop Switching Animation|Show Desktop Animation|Peek at Desktop Animation""".replace("\n", "").split("|"))


def texts():
    out = {}
    lit = r'"((?:[^"\\]|\\.)*)"'

    def add(s):
        if not SAME.fullmatch(s):
            out.setdefault(s, None)

    def walk(o):
        if isinstance(o, list):
            [walk(x) for x in o]
        elif isinstance(o, dict):
            for k, v in o.items():
                if k in KEYS and isinstance(v, str):
                    add(v)
                elif k == "labels":
                    [add(x) for x in v.values() if isinstance(x, str)]
                elif k in ("pages", "keywords") and isinstance(v, list):
                    [add(x) for x in v if isinstance(x, str)]
                elif k == "modules":
                    [add(x) for x in v]
                walk(v)

    un = lambda s: json.loads('"' + re.sub(r"\\\n\s*", "", s) + '"')
    for f in sorted((repo / "crates/dial/ui").rglob("*.slint")):
        [add(un(m)) for m in re.findall(r"@tr\(" + lit, f.read_text())]
    for f in sorted((repo / "crates").rglob("src/**/*.rs")):
        code = f.read_text().split("#[cfg(test)]")[0]
        [add(un(m)) for m in re.findall(r"\b(?:tr!|t)\(\s*" + lit, code)]
        if f.name in ("devices.rs", "kwin.rs"):
            # Plain literals here: provider/mod.rs translates what comes out.
            for m in re.findall(lit, re.sub(r"//.*", "", code)):
                if re.fullmatch(r"[A-ZÁÉÍÓÚ][a-záéíóúñ]+( .*)?", m) and " Entry" not in m and m not in ENGLISH:
                    add(un(m))
    for f in sorted((repo / "data").rglob("*.toml")):
        walk(tomllib.loads(f.read_text()))
    return list(out)


if __name__ == "__main__":
    all_ = texts()
    lacking = 0
    want = sys.argv[1] if len(sys.argv) > 1 else ""
    for f in sorted((repo / "data/i18n").glob("*.json")):
        have = json.loads(f.read_text())
        lack = [t for t in all_ if t not in have]
        extra = [t for t in have if t not in all_]
        if want == f.stem:
            print("\n".join(json.dumps(t, ensure_ascii=False) for t in lack))
        elif want in ("", "--prune"):
            print(f"{f.stem}: {len(have)} of {len(all_)}, {len(lack)} missing, {len(extra)} unused")
        lacking += len(lack)
        if want == "--prune" and extra:
            f.write_text(json.dumps({t: have[t] for t in all_ if t in have}, ensure_ascii=False, indent=0) + "\n")
    sys.exit(lacking > 0)
