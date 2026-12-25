#!/bin/sh
# Rebuilds data/plasma.tsv from the systems kept for the tests (Plasma 6 only).
set -eu
cd "$(dirname "$0")/.."
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
for f in crates/dial-core/tests/plasma/6.*.tar.xz; do
    mkdir "$tmp/$(basename "$f" .tar.xz)"
    tar xf "$f" -C "$tmp/$(basename "$f" .tar.xz)"
done
LANG=C cargo run -q -p dial -- known "$tmp"/* > "$tmp.tsv"
mv "$tmp.tsv" data/plasma.tsv
