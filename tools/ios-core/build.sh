#!/usr/bin/env bash
# Build the Rust core (music-ffi) for the iPhone app and regenerate its Swift bindings.
# Runs on a Mac from a checkout of this repo: it needs Xcode's clang for the UniFFI
# header and rustup's iOS targets. See README.md beside it.
#
#   tools/ios-core/build.sh            # simulator + device + bindings
#   MUSIC_IOS_TARGETS=sim bash ...     # the simulator's, arm64 and x86_64 in one library
#   MUSIC_IOS_TARGETS=sim-x86 bash ... # an Intel Mac's simulator alone
#   MUSIC_IOS_TARGETS=device bash ...  # the phone's
#   MUSIC_IOS_PROFILE=debug bash ...   # a debug core (default: release, what ships)
#
# Outputs:
#   rust/ios/libs/sim/libmusic_ffi.a                 the simulator's
#   rust/ios/libs/aarch64-apple-ios/libmusic_ffi.a   the phone's
#   App/Generated/MusicFFI/                          the bindings, read from the library built
#
# CARGO_TARGET_DIR is honoured, so CI keeps one target folder between runs.
set -euo pipefail

REPO=$(cd "$(dirname "$0")/../.." && pwd)
CARGO=${CARGO:-$HOME/.cargo/bin/cargo}
# No incremental files: they only grow, and every build here is a fresh one.
export CARGO_INCREMENTAL=0
TARGETS=${MUSIC_IOS_TARGETS:-"sim device"}
PROFILE=${MUSIC_IOS_PROFILE:-release}

cd "$REPO/rust"
TARGET_DIR=${CARGO_TARGET_DIR:-$REPO/rust/target}
FLAG=""
[ "$PROFILE" = release ] && FLAG="--release"

build_target() {
    local target=$1
    echo "== music-ffi for $target ($PROFILE)"
    # shellcheck disable=SC2086
    "$CARGO" build -p music-ffi --target "$target" $FLAG
}

case " $TARGETS " in
    *" sim "*)
        # rust's `-sim` triple is rejected by signalsmith-stretch's bindgen: the
        # VM's clang knows `ios-simulator`, not `ios-sim`. The override replaces
        # the target bindgen passes to clang.
        BINDGEN_EXTRA_CLANG_ARGS="--target=arm64-apple-ios-simulator" build_target aarch64-apple-ios-sim
        BINDGEN_EXTRA_CLANG_ARGS="--target=x86_64-apple-ios-simulator" build_target x86_64-apple-ios
        mkdir -p "$REPO/rust/ios/libs/sim"
        lipo -create \
            "$TARGET_DIR/aarch64-apple-ios-sim/$PROFILE/libmusic_ffi.a" \
            "$TARGET_DIR/x86_64-apple-ios/$PROFILE/libmusic_ffi.a" \
            -output "$REPO/rust/ios/libs/sim/libmusic_ffi.a"
        ;;
esac
case " $TARGETS " in
    *" sim-x86 "*)
        # The Intel build VM's simulator only: one architecture, half the build.
        BINDGEN_EXTRA_CLANG_ARGS="--target=x86_64-apple-ios-simulator" build_target x86_64-apple-ios
        mkdir -p "$REPO/rust/ios/libs/sim"
        cp "$TARGET_DIR/x86_64-apple-ios/$PROFILE/libmusic_ffi.a" "$REPO/rust/ios/libs/sim/libmusic_ffi.a"
        ;;
esac
case " $TARGETS " in
    *" device "*)
        build_target aarch64-apple-ios
        mkdir -p "$REPO/rust/ios/libs/aarch64-apple-ios"
        cp "$TARGET_DIR/aarch64-apple-ios/$PROFILE/libmusic_ffi.a" "$REPO/rust/ios/libs/aarch64-apple-ios/"
        ;;
esac

# The bindings come from the library just built: the same exports, whatever it was built
# for, so the core is never compiled a second time for the build machine. Regenerated
# every time, so they can never fall out of step with the library (a mismatch is a
# checksum failure when the app starts). The generator is its own small crate.
case " $TARGETS " in
    *" device "*) LIBRARY="$TARGET_DIR/aarch64-apple-ios/$PROFILE/libmusic_ffi.a" ;;
    *) LIBRARY="$TARGET_DIR/x86_64-apple-ios/$PROFILE/libmusic_ffi.a" ;;
esac
[ -f "$LIBRARY" ] || { echo "no library to read the bindings from: $LIBRARY" >&2; exit 1; }
echo "== bindings from $LIBRARY"
mkdir -p "$REPO/App/Generated"
CARGO_PROFILE_RELEASE_DEBUG=0 "$CARGO" run --release -p uniffi-bindgen -- generate \
    --library "$LIBRARY" \
    --language swift \
    --out-dir "$REPO/App/Generated/MusicFFI"

echo "done: rust/ios/libs/ and App/Generated/MusicFFI/"
