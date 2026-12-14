#!/bin/sh
# Packs a built `sonic` into the release tarball that Linux/get.sh installs:
#
#   tools/linux-release/package.sh BINARY OUT_DIR
#
# writes OUT_DIR/Music-linux-x86_64.tar.gz and its .sha256. The tarball is
# Music/{sonic, BUILD, Linux/{get.sh, install.sh, Resources/...}}; BUILD is the
# commit (COMMIT, else HEAD) and the time, which Settings > Updates compares with the newest.
# Build the binary first with the release profile as it is, line tables kept, so a crash
# report's backtrace names files and lines (about 47 MB packed, 16 MB without them):
#   cargo build --release --locked -p music-linux --manifest-path rust/Cargo.toml
set -eu
binary=$1
out=$2
ROOT=$(cd "$(dirname "$0")/../.." && pwd)
[ -x "$binary" ] || { echo "No binary at $binary." >&2; exit 1; }
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT INT TERM
mkdir -p "$work/Music/Linux"
install -m755 "$binary" "$work/Music/sonic"
cp -R "$ROOT/Linux/Resources" "$work/Music/Linux/Resources"
install -m755 "$ROOT/Linux/get.sh" "$ROOT/Linux/install.sh" "$work/Music/Linux/"
printf '%s %s\n' "${COMMIT:-$(git -C "$ROOT" rev-parse HEAD)}" "$(date -u +%Y-%m-%dT%H:%M:%SZ)" > "$work/Music/BUILD"
mkdir -p "$out"
tar -czf "$out/Music-linux-x86_64.tar.gz" -C "$work" Music
(cd "$out" && sha256sum Music-linux-x86_64.tar.gz > Music-linux-x86_64.tar.gz.sha256)
echo "packed $out/Music-linux-x86_64.tar.gz ($(du -h "$out/Music-linux-x86_64.tar.gz" | cut -f1)), $(cat "$work/Music/BUILD")"
