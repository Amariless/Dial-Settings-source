#!/usr/bin/env python3
"""Prints the licences of every library inside the program, for the packages."""
import collections, json, pathlib, subprocess, sys

repo = pathlib.Path(__file__).resolve().parent.parent
cargo = lambda *a: subprocess.run(["cargo", *a], cwd=repo, check=True, capture_output=True, text=True).stdout
tree = cargo("tree", "--locked", "-p", "dial", "-e", "normal", "--target", "x86_64-unknown-linux-gnu", "--prefix", "none", "-f", "{p}")
used = {tuple(l.split()[:2]) for l in tree.splitlines() if l.strip()}
texts, bare = collections.defaultdict(list), []
for p in sorted(json.loads(cargo("metadata", "--locked", "--format-version", "1"))["packages"], key=lambda p: p["name"]):
    if (p["name"], "v" + p["version"]) not in used or p["source"] is None:
        continue
    name = f'{p["name"]} {p["version"]} ({p["license"]}) {p["repository"] or ""}'.strip()
    folder = pathlib.Path(p["manifest_path"]).parent
    files = [f for f in sorted(folder.iterdir()) if f.is_file() and f.name.upper().startswith(("LICENSE", "LICENCE", "COPYING", "NOTICE", "UNLICENSE"))]
    if not files:
        bare.append(name)
    for f in files:
        texts[f.read_text(errors="replace").strip()].append(name)
print("Libraries inside Dial Settings and their licences.\n")
if bare:
    print("Their packages carry no licence text; the name of the licence is next to each one:\n")
    print("\n".join("  " + n for n in bare), "\n")
for text, names in sorted(texts.items(), key=lambda t: -len(t[1])):
    print("=" * 78 + "\n" + "\n".join(names) + "\n" + "-" * 78 + "\n" + text + "\n")
print(f"{len(used)} libraries, {len(texts)} texts, {len(bare)} without text", file=sys.stderr)
