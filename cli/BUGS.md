# Bugs found and how they ended

From round 2's tester and the redesign's own testing against an engine test copy.

- **TUI-1, the TUI crashed on connecting** (round 2, fixed then). Gone with the rewrite.
- **CLI-1, `play --album/--artist/--playlist` was refused (409)**: it sent the car's `playItem`.
  The commands now play what the engine's own album, artist and playlist pages play.
- **CLI-2, `play --artist` found no songs**: the list endpoint's artist has no albums. Now the
  artist page's Play.
- **TUI-2, `/` showed no input** (a test harness that typed the word "slash"). The new `/`
  opens a search prompt; covered by `tests/tui.sh`.
- **TUI-3, after a search, focus didn't always reach the results**: there is no focus to lose
  now; a search opens its results page with the first row selected. Covered by `tests/tui.sh`.
- **ENGINE-1, a track "ended" two seconds in on every test harness**: a test copy has no sound
  server, and with no output nothing pulled the audio through. `MUSIC_AUDIO=null` gives the
  engine a silent output that keeps real time; the workflows' seek and elapsed checks rely on
  it.
- **The spectrum stream crashed the engine** (found here, fixed before it shipped): it handed
  the sample ring a buffer of the wrong size, which is a precondition failure in the engine.
- **Downloads made from the terminal didn't show in Downloads** (found here, fixed): the
  folders follow the download catalog only once something shows them; the local API starts
  them.
