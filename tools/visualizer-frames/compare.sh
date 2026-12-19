#!/bin/sh
# Compares the phone's visualiser programs in two folders of .metal files pixel by pixel:
#
#     tools/visualizer-frames/compare.sh REFERENCE_FOLDER CANDIDATE_FOLDER
#
# On macOS with Xcode. Each folder's .metal files are built into one Metal library, as Xcode
# builds the app's (xcrun metal, then metallib), and metal.swift renders and compares them.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT INT TERM
build() {
    mkdir -p "$work/$2"
    for f in "$1"/*.metal; do
        xcrun -sdk macosx metal -c -I "$1" "$f" -o "$work/$2/$(basename "$f" .metal).air"
    done
    xcrun -sdk macosx metallib "$work/$2"/*.air -o "$work/$2.metallib"
}
build "$1" reference
build "$2" candidate
swift "$here/metal.swift" "$work/reference.metallib" "$work/candidate.metallib"
