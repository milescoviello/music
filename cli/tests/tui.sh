#!/bin/sh
# The TUI's workflows, typed into a pseudo-terminal (screen.py) against an engine test copy.
# Run where engine.json is: MCLI=... sh tests/tui.sh
set -u
here=$(dirname "$0")
fails=0
# The engine first: a TUI started before it is up tries to start one of its own.
for i in $(seq 1 40); do "${MCLI:-mcli}" doctor >/dev/null 2>&1 && break; sleep 0.5; done
run() {
  name=$1; shift
  if python3 "$here/screen.py" "$@" >/tmp/mcli-tui.out 2>&1; then echo "ok    $name"; else echo "FAIL  $name"; cat /tmp/mcli-tui.out; fails=$((fails + 1)); fi
}
run "tabs at 80x24"            --size 80x24 wait:1 expect:Home expect:Library expect:Settings expect:"Jump Back In"
run "tabs at full screen"      --size 200x60 wait:1 expect:"Made for You" expect:Stations
run "search from /"            --size 100x30 / love enter wait:3 expect:Songs
run "open an album, its menu"  --size 100x30 2 wait:1 expect:Playlists down down down enter wait:2 expect:"a  " m wait:1 expect:"enter choose"
run "queue tab"                --size 100x30 4 wait:2 expect:"Up Next"
run "now tab"                  --size 100x30 5 wait:2 expect:"Playing From" expect:Quality
run "lyrics tab"               --size 100x30 6 wait:2 expect:Lyrics
run "devices tab"              --size 100x30 7 wait:2 expect:"This Computer"
run "settings: a page, a step" --size 100x30 8 wait:1 expect:Playback down down down enter wait:1 expect:"Loudness Leveling" down down enter wait:1 expect:"Limiter: Off" enter wait:1 expect:"Limiter: On"
run "rank songs: a pick, undo" --size 100x30 : rank enter wait:2 expect:"Which is better?" enter wait:2 expect:"Which is better?" u wait:1 expect:"Undid the last pick"
run "a page's actions"         --size 100x30 a wait:1 expect:"Shuffle Library"
run "help"                     --size 100x30 ? wait:1 expect:"Rank Songs"
run "spectrum"                 --size 100x30 v wait:2 expect:Spectrum
run "go to any route"          --size 100x30 : stats enter wait:3 expect:"Your Listening, All Time"
[ $fails -eq 0 ] && echo "all TUI workflows passed" || { echo "$fails failed"; exit 1; }
