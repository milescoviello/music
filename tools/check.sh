#!/bin/sh
# The one check before every push, and the one CI runs: formatting, clippy with warnings
# as errors, and the tests, for the Rust workspace and mcli. On macOS (CHECK_IOS=0 skips
# it) also the iPhone app: the Rust core for the simulator, the Swift logic tests, and the
# app's tests in the simulator named by IOS_DESTINATION.
set -eu
cd "$(dirname "$0")/.."

step() { printf '\n== %s\n' "$*"; }

step "format"
(cd rust && cargo fmt --all --check)
(cd cli && cargo fmt --all --check)

step "clippy, warnings as errors"
(cd rust && cargo clippy --locked --workspace --all-targets -- -D warnings)
(cd cli && cargo clippy --locked --all-targets -- -D warnings)

step "tests"
# The desktop app's tests use GTK, which needs a display: a virtual one where there is none.
display=""
if [ "$(uname)" = Linux ] && [ -z "${DISPLAY:-}${WAYLAND_DISPLAY:-}" ]; then
    command -v xvfb-run >/dev/null || { echo "The desktop app's tests need a display: install xvfb (xvfb-run)."; exit 1; }
    display="xvfb-run -a"
fi
(cd rust && $display cargo test --locked --workspace)
(cd cli && cargo test --locked)

if [ "$(uname)" = Darwin ] && [ "${CHECK_IOS:-1}" = 1 ]; then
    step "iPhone app"
    MUSIC_IOS_TARGETS="${MUSIC_IOS_TARGETS:-sim}" bash tools/ios-core/build.sh
    swift test --disable-sandbox
    "${XCODEBUILD:-xcodebuild}" test -project Music.xcodeproj -scheme Music \
        -destination "${IOS_DESTINATION:-platform=iOS Simulator,name=iPhone 17 Pro}" \
        CODE_SIGN_STYLE=Manual CODE_SIGN_IDENTITY="-" DEVELOPMENT_TEAM=""
fi

step "all passed"
