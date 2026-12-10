#!/bin/sh
# Builds Sonic for Linux and installs it for this user: the `sonic` command, its
# launcher entry and its icon. PREFIX moves it (default ~/.local). `music` and
# `music-update`, its names before, stay as links to them: older builds update and
# reopen themselves by those names.
#
#   Linux/install.sh               build in release and install
#   Linux/install.sh --update      pull the latest, rebuild, reinstall, restart the app
#   Linux/install.sh --prebuilt    install the ready-made `sonic` beside this folder (from
#                                  a release: Linux/get.sh), with no Rust and no building;
#                                  a running app keeps going until it is reopened
#   Linux/install.sh --uninstall   remove what it installed (settings and downloads stay)
#
# CARGO_BUILD_FLAGS is passed to `cargo build` (say, `--jobs 2` on a small machine).
# Installing also adds `sonic-update`, which runs --update with the same settings.
#
# Nothing here touches what the app keeps: settings in ~/.config/music.plist, the
# sign-in, the queue, library cache and downloads under
# ~/.local/share/com.milescoviello.Music. An update backs the settings up first.
set -eu

ID=com.milescoviello.Music
PREFIX=${PREFIX:-$HOME/.local}
ROOT=$(cd "$(dirname "$0")/.." && pwd)
SIZES="64 128 256 512"
CONFIG="$PREFIX/share/$ID/install.conf"

uninstall() {
    rm -f "$PREFIX/bin/sonic" "$PREFIX/bin/sonic-update" "$PREFIX/bin/music" "$PREFIX/bin/music-update"
    rm -f "$PREFIX/share/applications/$ID.desktop" "$CONFIG"
    rm -rf "$PREFIX/share/$ID/fonts"
    for size in $SIZES; do rm -f "$PREFIX/share/icons/hicolor/${size}x$size/apps/$ID.png"; done
    refresh
    echo "Removed. Settings are in ~/.config/music.plist, the library cache and downloads in ~/.local/share/$ID."
}

refresh() {
    command -v update-desktop-database >/dev/null && update-desktop-database -q "$PREFIX/share/applications" 2>/dev/null || true
    # A changed folder is what tells a running desktop to look again. No icon cache is
    # written: one in ~/.local would hide icons that other apps add there later.
    touch "$PREFIX/share/icons/hicolor" 2>/dev/null || true
}

update=""
prebuilt=""
case "${1:-}" in
    --uninstall) uninstall; exit 0 ;;
    --update) update=1 ;;
    --prebuilt) prebuilt=1 ;;
    "") ;;
    *) sed -n '2,19s/^# \{0,1\}//p' "$0"; exit 0 ;;
esac

if [ -n "$prebuilt" ]; then
    [ -x "$ROOT/sonic" ] || { echo "No ready-made sonic beside Linux/: get it with Linux/get.sh." >&2; exit 1; }
    binary="$ROOT/sonic"
else
# What the build links against, by pkg-config name, with the package that provides it
# on Fedora / Debian and Ubuntu / Arch. FFmpeg's bindings are generated at build time,
# which needs libclang.
missing=""
for module in gtk4 libadwaita-1 libavformat libavcodec libavdevice libavfilter libswscale libswresample libavutil libpulse; do
    pkg-config --exists "$module" 2>/dev/null || missing="$missing $module"
done
if ! command -v cargo >/dev/null; then
    echo "Rust is needed: https://rustup.rs (or your distribution's rust and cargo)." >&2
    exit 1
fi
if [ -n "$missing" ]; then
    cat >&2 <<EOF
Missing development files for:$missing

  Fedora:         sudo dnf install gtk4-devel libadwaita-devel ffmpeg-free-devel pulseaudio-libs-devel clang-devel
  Debian, Ubuntu: sudo apt install libgtk-4-dev libadwaita-1-dev libavformat-dev libavcodec-dev libavdevice-dev libavfilter-dev libswscale-dev libswresample-dev libpulse-dev libclang-dev
  Arch:           sudo pacman -S gtk4 libadwaita ffmpeg libpulse clang
EOF
    exit 1
fi

cd "$ROOT"
if [ -n "$update" ]; then
    # Only a fast-forward: a checkout with work of its own in it is left alone, and the
    # build below uses what is there.
    if git rev-parse --abbrev-ref '@{upstream}' >/dev/null 2>&1; then
        git pull --ff-only || echo "Could not fast-forward; building what is checked out." >&2
    else
        echo "No upstream branch to pull from; building what is checked out." >&2
    fi
    if [ -f "$HOME/.config/music.plist" ]; then
        cp -p "$HOME/.config/music.plist" "$HOME/.config/music.plist.bak"
    fi
fi

# The app is the Rust workspace's `music-linux`; the lock file pins every dependency.
# shellcheck disable=SC2086
cargo build --release --locked -p music-linux --manifest-path "$ROOT/rust/Cargo.toml" ${CARGO_BUILD_FLAGS:-}
binary="$ROOT/rust/target/release/sonic"
fi
cd "$ROOT"

# A running copy is asked to quit first: it saves the queue and its settings as it goes,
# and comes back where it was. Not for a ready-made one: the running app keeps its own
# copy of the old binary until it is reopened, from its Settings or by hand.
running=""
if [ -z "$prebuilt" ] && pgrep -x 'sonic|music' >/dev/null 2>&1; then
    running=1
    pkill -TERM -x 'sonic|music' || true
    for _ in 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 19 20; do
        pgrep -x 'sonic|music' >/dev/null 2>&1 || break
        sleep 0.5
    done
fi

# Written beside, then moved into place, so nothing ever sees half a binary.
install -Dm755 "$binary" "$PREFIX/bin/sonic.new"
mv -f "$PREFIX/bin/sonic.new" "$PREFIX/bin/sonic"
ln -sfn sonic "$PREFIX/bin/music"
# The launcher entry names the binary by path: ~/.local/bin is not on every session's PATH.
# Its right-click actions too, which run the same binary with --action.
mkdir -p "$PREFIX/share/applications"
sed "s|^Exec=sonic|Exec=$PREFIX/bin/sonic|" "Linux/Resources/$ID.desktop" > "$PREFIX/share/applications/$ID.desktop"
for size in $SIZES; do
    install -Dm644 "Linux/Resources/icons/hicolor/${size}x$size/apps/$ID.png" "$PREFIX/share/icons/hicolor/${size}x$size/apps/$ID.png"
done
# Inter, the app's typeface, which the app loads itself rather than installing it for
# every program.
for font in InterVariable.ttf InterVariable-Italic.ttf Inter-LICENSE.txt; do
    install -Dm644 "Linux/Resources/fonts/$font" "$PREFIX/share/$ID/fonts/$font"
done
refresh

# Which build this is, for the app's Settings and its update check: the commit and when.
mkdir -p "$PREFIX/share/$ID"
if [ -n "$prebuilt" ] && [ -f "$ROOT/BUILD" ]; then
    cp "$ROOT/BUILD" "$PREFIX/share/$ID/BUILD"
else
    printf '%s %s\n' "$(git -C "$ROOT" rev-parse HEAD 2>/dev/null || echo unknown)" "$(date -u +%Y-%m-%dT%H:%M:%SZ)" > "$PREFIX/share/$ID/BUILD"
fi

if [ -n "$prebuilt" ]; then
    # `sonic-update` fetches the newest ready-made build and installs it the same way.
    install -Dm755 "$ROOT/Linux/get.sh" "$PREFIX/bin/sonic-update"
    rm -f "$CONFIG"
else
    # `sonic-update` remembers where the source is and how this machine builds it.
    mkdir -p "$(dirname "$CONFIG")"
    {
        printf "ROOT='%s'\n" "$ROOT"
        printf "CARGO_BUILD_FLAGS='%s'\n" "${CARGO_BUILD_FLAGS:-}"
        printf "LD_LIBRARY_PATH='%s'\n" "${LD_LIBRARY_PATH:-}"
    } > "$CONFIG"
    cat > "$PREFIX/bin/sonic-update" <<EOF
#!/bin/sh
# Pulls the latest Sonic, rebuilds and reinstalls it, and restarts it if it was open.
set -a
. "$CONFIG"
set +a
exec "\$ROOT/Linux/install.sh" --update
EOF
    chmod 755 "$PREFIX/bin/sonic-update"
fi
ln -sfn sonic-update "$PREFIX/bin/music-update"

if [ -n "$running" ]; then
    setsid "$PREFIX/bin/sonic" >/dev/null 2>&1 < /dev/null &
    echo "Updated and restarted $PREFIX/bin/sonic."
elif [ -n "$prebuilt" ] && pgrep -x 'sonic|music' >/dev/null 2>&1; then
    echo "Installed. Sonic is open: reopen it to use the new build."
else
    echo "Installed $PREFIX/bin/sonic. Start it from the app launcher (Sonic), or run: $PREFIX/bin/sonic"
fi
echo "To update later: sonic-update"
