#!/usr/bin/env python3
"""Keeps the part of a Plasma system that Dial reads, for its tests.

usage: plasma-fixture.py ROOT VERSION
ROOT holds unpacked packages of a distribution (or is "/"). Schemas and
metadata are copied as they are. Libraries are replaced by a list of the
setting names found in them, which is all that Dial looks for.
"""
import pathlib, re, shutil, sys, tarfile, tempfile, tomllib

root, version = pathlib.Path(sys.argv[1]), sys.argv[2]
repo = pathlib.Path(__file__).resolve().parent.parent
libs = ["usr/lib", "usr/lib64", "usr/lib/x86_64-linux-gnu"]


def proofs():
    for f in (repo / "data").rglob("*.toml"):
        data = tomllib.loads(f.read_text())
        groups = [data] if "app" in data else [v for v in data.values() if isinstance(v, dict)]
        for g in groups:
            for s in g.get("setting", []):
                if "proof" in s:
                    yield s["proof"], s["key"]


with tempfile.TemporaryDirectory() as tmp:
    out = pathlib.Path(tmp)
    keep = [
        ("usr/share/config.kcfg", r".*\.kcfg"),
        ("usr/share/kwin", r".*(metadata\.json|contents/config/main\.xml|builtin-effects/.*\.json)"),
        ("usr/share/kwin-wayland", r".*(metadata\.json|contents/config/main\.xml|builtin-effects/.*\.json)"),
        ("usr/share/applications", r".*/kcm_[^/]*\.desktop"),
    ]
    for base, want in keep:
        for f in (root / base).rglob("*"):
            if f.is_file() and re.fullmatch(want, str(f)):
                to = out / f.relative_to(root)
                to.parent.mkdir(parents=True, exist_ok=True)
                shutil.copyfile(f, to)
    session = out / "usr/share/wayland-sessions/plasma.desktop"
    session.parent.mkdir(parents=True)
    session.write_text(f"[Desktop Entry]\nX-KDE-PluginInfo-Version={version}\n")
    found = {}
    for lib, key in proofs():
        for d in libs:
            files = sorted((root / d / lib).parent.glob(pathlib.Path(lib).name + "*"))
            if files:
                blob = files[-1].read_bytes()
                names = found.setdefault(d + "/" + lib, [])
                if key.encode("utf-16le") in blob or key.encode() in blob:
                    names.append(key)
                break
    for lib, keys in found.items():
        to = out / lib
        to.parent.mkdir(parents=True, exist_ok=True)
        to.write_text("\n".join(sorted(set(keys))))
    dest = repo / f"crates/dial-core/tests/plasma/{version}.tar.xz"
    with tarfile.open(dest, "w:xz", preset=9) as t:
        t.add(out / "usr", "usr", filter=lambda i: (setattr(i, "mtime", 0), setattr(i, "uid", 0), setattr(i, "gid", 0), setattr(i, "uname", ""), setattr(i, "gname", ""), i)[-1])
    print(dest.name, dest.stat().st_size // 1024, "KB,", len(found), "libraries")
